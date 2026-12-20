import { useRef, useState } from "react";
import { Check, Copy, Download } from "lucide-react";
import type { Grid } from "./types";

function exportCsv({ columns, rows }: Grid) {
  const csv = [columns, ...rows]
    .map((row) =>
      row
        .map((value) => '"' + (value ?? "").replaceAll('"', '""') + '"')
        .join(","),
    )
    .join("\r\n");
  const url = URL.createObjectURL(
    new Blob([csv], { type: "text/csv;charset=utf-8" }),
  );
  const link = document.createElement("a");
  link.href = url;
  link.download = "query-results.csv";
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function ResultGrid({ grid }: { grid: Grid }) {
  const { columns, rows, total } = grid;
  const [selected, setSelected] = useState(new Set<number>());
  const anchor = useRef(0);
  const [copyStatus, setCopyStatus] = useState("");

  async function copy() {
    const data = selected.size ? rows.filter((_, i) => selected.has(i)) : rows;
    try {
      await navigator.clipboard.writeText(
        [columns, ...data].map((row) => row.join("\t")).join("\n"),
      );
      setCopyStatus("Copied");
    } catch {
      setCopyStatus("Copy unavailable");
    }
    setTimeout(() => setCopyStatus(""), 1600);
  }

  return (
    <>
      <div className="gridBar">
        <span className="spacer">
          {selected.size
            ? selected.size + " selected"
            : (rows.length < total ? rows.length + " of " : "") +
              total +
              (total === 1 ? " row" : " rows")}
        </span>
        <button title="Copy with headers" onClick={copy}>
          {copyStatus === "Copied" ? <Check /> : <Copy />}{" "}
          {copyStatus || "Copy"}
        </button>
        <button title="Export CSV" onClick={() => exportCsv(grid)}>
          <Download /> CSV
        </button>
      </div>
      <div
        className="scroll sqlGrid"
        tabIndex={0}
        onKeyDown={(e) => {
          if (!e.ctrlKey && !e.metaKey) return;
          if (e.key === "a") {
            e.preventDefault();
            setSelected(new Set(rows.keys()));
          } else if (e.key === "c") {
            e.preventDefault();
            void copy();
          }
        }}
      >
        <table aria-label="Query results">
          <thead>
            <tr>
              <th>#</th>
              {columns.map((col, i) => (
                <th key={i}>{col}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row, i) => (
              <tr key={i} className={selected.has(i) ? "selected" : ""}>
                <th scope="row">
                  <button
                    aria-pressed={selected.has(i)}
                    onClick={(e) => {
                      if (e.shiftKey) {
                        const start = Math.min(anchor.current, i);
                        setSelected(
                          new Set(
                            Array.from(
                              { length: Math.abs(anchor.current - i) + 1 },
                              (_, n) => start + n,
                            ),
                          ),
                        );
                      } else {
                        anchor.current = i;
                        const next = new Set(
                          e.ctrlKey || e.metaKey ? selected : [],
                        );
                        if (next.has(i)) next.delete(i);
                        else next.add(i);
                        setSelected(next);
                      }
                    }}
                  >
                    {i + 1}
                  </button>
                </th>
                {row.map((value, j) => (
                  <td key={j} title={value ?? "NULL"}>
                    {value ?? <em>NULL</em>}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
