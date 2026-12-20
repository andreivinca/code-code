import { useEffect, useRef, useState } from "react";
import { Expand, RotateCcw } from "lucide-react";

const modes = [
  {
    id: "chat",
    label: "Chat",
    hint: "Click the crown beside a remote machine to open its Lead and see its projects.",
  },
  {
    id: "workspace",
    label: "All panels",
    hint: "Click a project name to switch. The + menu in Projects previews the desktop commands.",
  },
  {
    id: "debug",
    label: "Debug",
    hint: "Try Step over in Debug, then open Watch and enter stations.Length.",
  },
  {
    id: "sql",
    label: "SQL",
    hint: "Change DESC to ASC and choose Run, or open a table in Databases.",
  },
] as const;
export type PreviewMode = (typeof modes)[number]["id"];

// Keep both the embedded and full-screen demo on the same Pages build.
function demoUrl(mode: PreviewMode) {
  const revision = import.meta.env.DEMO_REVISION;
  const query = [mode === "workspace" ? "" : mode, revision && "v=" + revision]
    .filter(Boolean)
    .join("&");
  return "./demo.html" + (query ? "?" + query : "");
}

export function Preview({ preset = "chat" }: { preset?: PreviewMode }) {
  const frame = useRef<HTMLDivElement>(null);
  const [width, measure] = useState(0);
  const [mode, select] = useState(() => modes.find((m) => m.id === preset)!);
  const [session, reset] = useState(0);
  const src = demoUrl(mode.id);
  useEffect(() => {
    const resize = new ResizeObserver(([entry]) =>
      measure(entry.contentRect.width),
    );
    resize.observe(frame.current!);
    return () => resize.disconnect();
  }, []);
  const compact = width < 620;
  const scrollPanels = compact && mode.id === "workspace";
  const scale = compact ? 1 : Math.min(1, width / 1260);
  const height = compact ? 540 : 740;
  return (
    <div className="preview" id="demo">
      <div className="previewHead">
        <strong>
          <i />
          <span>Interactive</span> demo
        </strong>
        <div>
          {modes.map((item) => (
            <button
              key={item.id}
              aria-pressed={mode === item}
              onClick={() => select(item)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <button title="Reset demo" onClick={() => reset(session + 1)}>
          <RotateCcw />
        </button>
        <a href={src} target="_blank" rel="noreferrer" title="Open full demo">
          <Expand />
        </a>
      </div>
      <div
        className={scrollPanels ? "frame scrollPanels" : "frame"}
        ref={frame}
        style={{ height: Math.round(height * scale) }}
      >
        {width > 0 && (
          <iframe
            key={session + mode.id}
            title="Interactive code-code IDE"
            src={src}
            style={{
              width: scrollPanels ? 1260 : width / scale,
              height,
              transform: "scale(" + scale + ")",
            }}
          />
        )}
      </div>
      <p>
        {scrollPanels
          ? "Swipe sideways to explore all five panels."
          : compact && mode.id === "chat"
            ? "Open Projects from the bottom bar, then tap a machine’s crown to open its Lead."
            : mode.hint}{" "}
        <span>
          {mode.id === "sql"
            ? "PostgreSQL runs in your browser. Reset restores the sample data."
            : "Simulated locally. Resetting clears edits."}
        </span>
      </p>
    </div>
  );
}
