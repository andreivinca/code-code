import { useRef, useState } from "react";
import type { Workspace } from "../data";
import { HighlightedCode } from "./HighlightedCode";
export function CodeEditor({
  ws,
  update,
  position,
}: {
  ws: Workspace;
  update: (patch: Partial<Workspace>) => void;
  position: (s: string) => void;
}) {
  const value = ws.files[ws.active];
  const backdrop = useRef<HTMLPreElement>(null);
  const [line, setLine] = useState(1);
  if (!ws.active) return <div className="empty">Open a file from Explorer</div>;
  return (
    <div className="code">
      <pre ref={backdrop}>
        <HighlightedCode
          value={value}
          line={line}
          debugLine={ws.active === "Program.cs" ? ws.debugLine : 0}
        />
      </pre>
      <textarea
        aria-label="Code editor"
        wrap="off"
        spellCheck={false}
        value={value}
        onScroll={(e) => {
          backdrop.current!.scrollTop = e.currentTarget.scrollTop;
          backdrop.current!.scrollLeft = e.currentTarget.scrollLeft;
        }}
        onSelect={(e) => {
          const el = e.currentTarget,
            lines = el.value.slice(0, el.selectionStart).split("\n");
          setLine(lines.length);
          position(
            "Ln: " + lines.length + "   Ch: " + (lines.at(-1)!.length + 1),
          );
        }}
        onChange={(e) =>
          update({ files: { ...ws.files, [ws.active]: e.target.value } })
        }
      />
    </div>
  );
}
