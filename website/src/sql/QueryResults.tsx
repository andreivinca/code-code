import { useEffect, useState } from "react";
import { Table2, X } from "lucide-react";
import { useDemo } from "../state";
import { ResultGrid } from "./ResultGrid";

export function QueryResults() {
  const { ws, database } = useDemo();
  const result = database.results[ws.active];
  const [index, select] = useState(0);
  useEffect(() => select(0), [result]);
  if (database.pending === ws.active)
    return (
      <div className="queryResults" role="status">
        <p>
          {database.schema.length
            ? "Running query…"
            : "Starting local PostgreSQL…"}
        </p>
      </div>
    );
  if (!result) return null;
  const grid = result.grids[index];
  return (
    <div className="queryResults">
      <div className="resultTabs">
        <div className="tabs">
          {result.grids.map((_, i) => (
            <button
              key={i}
              className="tab"
              aria-pressed={index === i}
              onClick={() => select(i)}
            >
              <Table2 /> Results{result.grids.length > 1 ? " " + (i + 1) : ""}
            </button>
          ))}
          <button
            className="tab"
            aria-pressed={!grid}
            onClick={() => select(result.grids.length)}
          >
            Messages
          </button>
        </div>
        <button
          title="Close results"
          onClick={() => database.dismiss(ws.active)}
        >
          <X />
        </button>
      </div>
      {grid ? (
        <ResultGrid grid={grid} key={index} />
      ) : (
        <pre className="scroll" role={result.error ? "alert" : "status"}>
          {result.message}
        </pre>
      )}
    </div>
  );
}
