import { useEffect, useRef, useState } from "react";
import { exampleQuery, exampleTab } from "./example";
import type { QueryResult, Relation, Reply } from "./types";

export function useDatabase(active: boolean) {
  const worker = useRef<Worker | null>(null);
  const editor = useRef<HTMLTextAreaElement>(null);
  const started = useRef(false);
  const [results, setResults] = useState<Record<string, QueryResult>>({});
  const [schema, setSchema] = useState<Relation[]>([]);
  const [pending, setPending] = useState<string | null>(null);
  const [schemaError, setSchemaError] = useState("");

  function dismiss(tab: string) {
    setResults((all) => {
      const next = { ...all };
      delete next[tab];
      return next;
    });
  }
  function finish(tab: string, { schema, result }: Reply) {
    if (schema) setSchema(schema);
    if (tab) setResults((all) => ({ ...all, [tab]: result }));
    else if (result.error) setSchemaError(result.message);
    setPending(null);
  }
  function disconnect(tab: string, message: string) {
    worker.current?.terminate();
    worker.current = null;
    setSchema([]);
    finish(tab, { result: { grids: [], message, error: true } });
  }
  function run(tab: string, sql: string) {
    if (pending !== null) return;
    setPending(tab);
    setSchemaError("");
    worker.current ??= new Worker(
      new URL("./database.worker.ts", import.meta.url),
      {
        type: "module",
      },
    );
    worker.current.onmessage = ({ data }: MessageEvent<Reply>) =>
      finish(tab, data);
    worker.current.onerror = () =>
      disconnect(
        tab,
        "Could not load PostgreSQL. Try running the query again.",
      );
    worker.current.postMessage(sql);
  }

  useEffect(() => {
    if (!active || started.current) return;
    started.current = true;
    run(exampleTab, exampleQuery);
  }, [active]);
  useEffect(() => () => worker.current?.terminate(), []);

  function runEditor(tab: string) {
    const el = editor.current;
    if (!el || !tab) return;
    const selection = el.value.slice(el.selectionStart, el.selectionEnd);
    run(tab, selection || el.value);
  }

  return {
    editor,
    schema,
    schemaError,
    pending,
    results,
    dismiss,
    runEditor,
    run,
    refresh: () => run("", ""),
    stop: () =>
      disconnect(
        pending ?? "",
        "Query stopped. The next run will reload the sample data.",
      ),
  };
}
