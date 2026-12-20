import { PGlite } from "@electric-sql/pglite";
import seed from "./seed.sql?raw";
import type { Grid, Relation, Reply } from "./types";

// Each demo gets a private in-memory database, created on its first SQL request.
let database: PGlite | undefined;

function cell(value: unknown) {
  if (value === null) return null;
  if (value instanceof Date)
    return value.toISOString().replace(/T00:00:00.000Z$/, "");
  return typeof value === "object" ? JSON.stringify(value) : String(value);
}

async function execute(sql: string): Promise<Reply> {
  if (!database) {
    const db = new PGlite();
    await db.exec(seed);
    database = db;
  }
  const grids: Grid[] = [];
  const messages: string[] = [];
  if (sql) {
    const results = await database.exec(sql, {
      rowMode: "array",
      onNotice: (notice) => {
        if (notice.message) messages.push(notice.message);
      },
    });
    for (const result of results) {
      const { fields, rows, command, rowCount } = result;
      if (fields.length) {
        grids.push({
          columns: fields.map((f) => f.name),
          rows: rows.slice(0, 5000).map((row) => (row as unknown[]).map(cell)),
          total: rows.length,
        });
      }
      messages.push([command, rowCount].join(" ").trim());
    }
  }
  const schema = await database.query<Relation>(`
    SELECT t.table_name AS name, t.table_type = 'VIEW' AS view,
      json_agg(json_build_object('name', c.column_name, 'type', c.data_type)
        ORDER BY c.ordinal_position) AS columns
    FROM information_schema.tables t
    JOIN information_schema.columns c USING (table_schema, table_name)
    WHERE t.table_schema = 'public'
    GROUP BY t.table_name, t.table_type ORDER BY t.table_name
  `);
  return {
    schema: schema.rows,
    result: { grids, message: messages.join("\n") || "Query completed." },
  };
}

self.onmessage = async ({ data }: MessageEvent<string>) => {
  try {
    self.postMessage(await execute(data));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    self.postMessage({
      result: { grids: [], message, error: true },
    } satisfies Reply);
  }
};
