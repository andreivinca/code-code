//! What a SQL Server database holds, read from its catalog views.

use anyhow::{Result, anyhow, bail};
use tiberius::{Row, ToSql};

use super::TdsClient;
use crate::schema::{ColumnInfo, IndexInfo, ObjectKind, ObjectName, Reference, SchemaObject};

/// Separates the column names of an index in one string; no name holds it.
const NAME_SEPARATOR: char = '\u{1f}';

pub(super) async fn databases(client: &mut TdsClient) -> Result<Vec<String>> {
    let rows = query(client, "SELECT name FROM sys.databases WHERE state = 0 AND HAS_DBACCESS(name) = 1 ORDER BY name", &[]).await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

pub(super) async fn schemas(client: &mut TdsClient) -> Result<Vec<String>> {
    let rows = query(client, "SELECT name FROM sys.schemas WHERE schema_id < 16384 AND name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest') ORDER BY name", &[]).await?;
    Ok(rows.iter().map(|row| text(row, 0)).collect())
}

pub(super) async fn objects(client: &mut TdsClient) -> Result<Vec<SchemaObject>> {
    let rows = query(
        client,
        "SELECT s.name, o.name, RTRIM(o.type),
                (SELECT SUM(p.rows) FROM sys.partitions p WHERE p.object_id = o.object_id AND p.index_id IN (0, 1))
         FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id
         WHERE o.type IN ('U', 'V', 'P', 'FN', 'IF', 'TF') AND o.is_ms_shipped = 0
         ORDER BY s.name, o.name",
        &[],
    )
    .await?;
    rows.iter()
        .map(|row| {
            let kind = match row.get::<&str, _>(2).unwrap_or_default() {
                "U" => ObjectKind::Table,
                "V" => ObjectKind::View,
                "P" => ObjectKind::Procedure,
                "FN" | "IF" | "TF" => ObjectKind::Function,
                other => bail!("unexpected kind of object {other}"),
            };
            Ok(SchemaObject { name: ObjectName::new(text(row, 0), text(row, 1)), kind, rows: row.get::<i64, _>(3) })
        })
        .collect()
}

pub(super) async fn columns(client: &mut TdsClient, object: &ObjectName) -> Result<Vec<ColumnInfo>> {
    let rows = query(
        client,
        "SELECT c.name,
                t.name + CASE
                    WHEN t.name IN ('varchar', 'char', 'varbinary', 'binary')
                        THEN '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length AS varchar(10)) END + ')'
                    WHEN t.name IN ('nvarchar', 'nchar')
                        THEN '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length / 2 AS varchar(10)) END + ')'
                    WHEN t.name IN ('decimal', 'numeric')
                        THEN '(' + CAST(c.precision AS varchar(10)) + ',' + CAST(c.scale AS varchar(10)) + ')'
                    WHEN t.name IN ('datetime2', 'time', 'datetimeoffset')
                        THEN '(' + CAST(c.scale AS varchar(10)) + ')'
                    ELSE '' END,
                c.is_nullable,
                OBJECT_DEFINITION(c.default_object_id),
                CAST(CASE WHEN c.is_identity = 1 OR c.is_computed = 1 OR t.name = 'timestamp' THEN 1 ELSE 0 END AS bit),
                (SELECT CAST(ic.key_ordinal AS smallint)
                 FROM sys.indexes i JOIN sys.index_columns ic ON ic.object_id = i.object_id AND ic.index_id = i.index_id
                 WHERE i.object_id = c.object_id AND i.is_primary_key = 1 AND ic.column_id = c.column_id),
                fk.schema_name, fk.table_name, fk.column_name
         FROM sys.columns c
         JOIN sys.types t ON t.user_type_id = c.user_type_id
         OUTER APPLY (
             SELECT TOP (1) SCHEMA_NAME(rt.schema_id) AS schema_name, rt.name AS table_name, rc.name AS column_name
             FROM sys.foreign_key_columns f
             JOIN sys.tables rt ON rt.object_id = f.referenced_object_id
             JOIN sys.columns rc ON rc.object_id = f.referenced_object_id AND rc.column_id = f.referenced_column_id
             WHERE f.parent_object_id = c.object_id AND f.parent_column_id = c.column_id
         ) fk
         WHERE c.object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2))
         ORDER BY c.column_id",
        &[&object.schema.as_str(), &object.name.as_str()],
    )
    .await?;
    Ok(rows
        .iter()
        .map(|row| {
            let references = match (row.get::<&str, _>(6), row.get::<&str, _>(7), row.get::<&str, _>(8)) {
                (Some(schema), Some(table), Some(column)) => Some(Reference { table: ObjectName::new(schema, table), column: column.to_string() }),
                _ => None,
            };
            ColumnInfo {
                name: text(row, 0),
                data_type: text(row, 1),
                nullable: row.get::<bool, _>(2).unwrap_or(true),
                default: row.get::<&str, _>(3).map(str::to_string),
                generated: row.get::<bool, _>(4).unwrap_or(false),
                primary_key: row.get::<i16, _>(5).map(|place| place as u16),
                references,
            }
        })
        .collect())
}

pub(super) async fn indexes(client: &mut TdsClient, table: &ObjectName) -> Result<Vec<IndexInfo>> {
    let rows = query(
        client,
        "SELECT i.name, i.is_unique, i.is_primary_key,
                (SELECT STRING_AGG(c.name, NCHAR(31)) WITHIN GROUP (ORDER BY ic.key_ordinal)
                 FROM sys.index_columns ic JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
                 WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.is_included_column = 0)
         FROM sys.indexes i
         WHERE i.object_id = OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)) AND i.type > 0
         ORDER BY i.is_primary_key DESC, i.name",
        &[&table.schema.as_str(), &table.name.as_str()],
    )
    .await?;
    Ok(rows
        .iter()
        .map(|row| IndexInfo {
            name: text(row, 0),
            unique: row.get::<bool, _>(1).unwrap_or(false),
            primary_key: row.get::<bool, _>(2).unwrap_or(false),
            columns: row.get::<&str, _>(3).map(|names| names.split(NAME_SEPARATOR).map(str::to_string).collect()).unwrap_or_default(),
        })
        .collect())
}

pub(super) async fn definition(client: &mut TdsClient, object: &ObjectName) -> Result<String> {
    let rows = query(client, "SELECT OBJECT_DEFINITION(OBJECT_ID(QUOTENAME(@P1) + '.' + QUOTENAME(@P2)))", &[&object.schema.as_str(), &object.name.as_str()]).await?;
    rows.first()
        .and_then(|row| row.get::<&str, _>(0))
        .map(str::to_string)
        .ok_or_else(|| anyhow!("{}.{} has no source the server shows (it may be encrypted)", object.schema, object.name))
}

async fn query(client: &mut TdsClient, sql: &str, parameters: &[&dyn ToSql]) -> Result<Vec<Row>> {
    let stream = client.query(sql, parameters).await.map_err(|error| anyhow!(super::describe(&error)))?;
    Ok(stream.into_first_result().await?)
}

fn text(row: &Row, index: usize) -> String {
    row.get::<&str, _>(index).unwrap_or_default().to_string()
}
