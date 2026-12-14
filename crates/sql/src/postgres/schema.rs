//! What a PostgreSQL database holds, read from its catalog.

use anyhow::{Result, bail};
use tokio_postgres::Client;

use crate::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName, Reference, SchemaObject};

/// The schemas that are the server's own: `pg_catalog`, the toast and temporary ones, and
/// `information_schema`.
const USER_SCHEMA: &str = "left(n.nspname, 3) <> 'pg_' AND n.nspname <> 'information_schema'";

pub(super) async fn databases(client: &Client) -> Result<Vec<String>> {
    let rows = client
        .query("SELECT datname::text FROM pg_database WHERE datallowconn AND NOT datistemplate AND has_database_privilege(datname, 'CONNECT') ORDER BY datname", &[])
        .await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

pub(super) async fn schemas(client: &Client) -> Result<Vec<String>> {
    let sql = format!("SELECT n.nspname::text FROM pg_namespace n WHERE {USER_SCHEMA} ORDER BY n.nspname");
    let rows = client.query(sql.as_str(), &[]).await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

pub(super) async fn objects(client: &Client) -> Result<Vec<SchemaObject>> {
    let sql = format!(
        "SELECT n.nspname::text, c.relname::text,
                CASE WHEN c.relkind IN ('v', 'm') THEN 'v' ELSE 't' END,
                CASE WHEN c.relkind IN ('r', 'p') AND c.reltuples >= 0 THEN c.reltuples::int8 END
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition AND {USER_SCHEMA}
         UNION ALL
         SELECT DISTINCT n.nspname::text, p.proname::text, CASE WHEN p.prokind = 'p' THEN 'p' ELSE 'f' END, NULL::int8
         FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
         WHERE p.prokind IN ('f', 'p') AND {USER_SCHEMA}
           AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e')
         ORDER BY 1, 2"
    );
    let rows = client.query(sql.as_str(), &[]).await?;
    rows.iter()
        .map(|row| {
            let kind = match row.get::<_, &str>(2) {
                "t" => ObjectKind::Table,
                "v" => ObjectKind::View,
                "p" => ObjectKind::Procedure,
                "f" => ObjectKind::Function,
                other => bail!("unexpected kind of object {other}"),
            };
            Ok(SchemaObject { name: ObjectName::new(row.get::<_, String>(0), row.get::<_, String>(1)), kind, rows: row.get(3) })
        })
        .collect()
}

pub(super) async fn columns(client: &Client, object: &ObjectName) -> Result<Vec<ColumnInfo>> {
    let rows = client
        .query(
            "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid),
                    a.attidentity <> '' OR a.attgenerated <> '' OR coalesce(pg_get_expr(d.adbin, d.adrelid), '') LIKE 'nextval(%',
                    (SELECT k.ord::int2 FROM pg_index i, unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord)
                     WHERE i.indrelid = a.attrelid AND i.indisprimary AND k.attnum = a.attnum),
                    fk.nspname::text, fk.relname::text, fk.attname::text
             FROM pg_attribute a
             LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
             LEFT JOIN LATERAL (
                 SELECT rn.nspname, r.relname, ra.attname
                 FROM pg_constraint con
                 JOIN pg_class r ON r.oid = con.confrelid
                 JOIN pg_namespace rn ON rn.oid = r.relnamespace
                 JOIN pg_attribute ra ON ra.attrelid = con.confrelid AND ra.attnum = con.confkey[array_position(con.conkey, a.attnum)]
                 WHERE con.conrelid = a.attrelid AND con.contype = 'f' AND a.attnum = ANY (con.conkey)
                 LIMIT 1
             ) fk ON true
             WHERE a.attrelid = format('%I.%I', $1::text, $2::text)::regclass AND a.attnum > 0 AND NOT a.attisdropped
             ORDER BY a.attnum",
            &[&object.schema, &object.name],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| {
            let references = match (row.get::<_, Option<String>>(6), row.get::<_, Option<String>>(7), row.get::<_, Option<String>>(8)) {
                (Some(schema), Some(table), Some(column)) => Some(Reference { table: ObjectName::new(schema, table), column }),
                _ => None,
            };
            ColumnInfo {
                name: row.get(0),
                data_type: row.get(1),
                nullable: row.get(2),
                default: row.get(3),
                generated: row.get(4),
                primary_key: row.get::<_, Option<i16>>(5).map(|place| place as u16),
                references,
            }
        })
        .collect())
}

pub(super) async fn indexes(client: &Client, table: &ObjectName) -> Result<Vec<IndexInfo>> {
    let rows = client
        .query(
            "SELECT ic.relname::text, i.indisunique, i.indisprimary,
                    array(SELECT pg_get_indexdef(i.indexrelid, k, true) FROM generate_series(1, i.indnkeyatts::int) AS k)
             FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid
             WHERE i.indrelid = format('%I.%I', $1::text, $2::text)::regclass
             ORDER BY i.indisprimary DESC, ic.relname",
            &[&table.schema, &table.name],
        )
        .await?;
    Ok(rows.iter().map(|row| IndexInfo { name: row.get(0), unique: row.get(1), primary_key: row.get(2), columns: row.get(3) }).collect())
}

pub(super) async fn definition(client: &Client, object: &ObjectName, kind: ObjectKind) -> Result<String> {
    let sql = match kind {
        ObjectKind::View => {
            "SELECT 'CREATE OR REPLACE VIEW ' || format('%I.%I', $1::text, $2::text) || E' AS\\n' || pg_get_viewdef(format('%I.%I', $1::text, $2::text)::regclass, true)"
        }
        ObjectKind::Procedure | ObjectKind::Function => {
            "SELECT string_agg(pg_get_functiondef(p.oid), E';\\n\\n' ORDER BY p.oid) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = $1 AND p.proname = $2"
        }
        ObjectKind::Table => bail!("A table's source is its columns; script it from its design"),
    };
    let row = client.query_one(sql, &[&object.schema, &object.name]).await?;
    row.get::<_, Option<String>>(0).ok_or_else(|| anyhow::anyhow!("{}.{} has no source the server shows", object.schema, object.name))
}
