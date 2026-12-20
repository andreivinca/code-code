import { useState } from "react";
import {
  ArrowRight,
  ChevronRight,
  ChevronDown,
  CornerDownRight,
  Play,
  Pause,
  RotateCcw,
  X,
} from "lucide-react";
import { useDemo } from "../state";
import "./debug.css";

const values: Record<string, string> = {
  stations: "Station[3]",
  "stations.Length": "3",
  "stations[0].Name": '"Atacama"',
  "stations[1].Name": '"La Palma"',
  "stations[2].Name": '"Mauna Kea"',
  count: "3",
  app: "WebApplication",
};
const sections = ["Call Stack", "Locals", "Watch"];
export function DebugPanel() {
  const { ws, debugAt, update, open } = useDemo();
  const [section, select] = useState("Locals");
  const [expanded, expand] = useState(true);
  const [expression, setExpression] = useState("");
  const paused = ws.debugLine > 0;
  const locals = [
    "stations",
    ...(expanded
      ? Object.keys(values).filter((key) => key.startsWith("stations["))
      : []),
    "count",
    "app",
  ];
  return (
    <div className="debugPanel">
      <div className="debugActions">
        <button
          title={paused ? "Resume execution" : "Break execution"}
          onClick={() => debugAt(paused ? -1 : 12)}
        >
          {paused ? <Play /> : <Pause />}
        </button>
        <button
          title="Step over"
          disabled={!paused}
          onClick={() => debugAt(ws.debugLine === 12 ? 13 : -1)}
        >
          <CornerDownRight />
        </button>
        <button title="Restart debugging" onClick={() => debugAt(12)}>
          <RotateCcw />
        </button>
        <span>
          {paused
            ? (ws.debugLine === 12
                ? "Paused at breakpoint"
                : "Paused after step") +
              " · Program.cs:" +
              ws.debugLine
            : "Running · localhost:5050"}
        </span>
      </div>
      <div className="scroll">
        {!paused ? (
          <p>Waiting for a request…</p>
        ) : section === "Call Stack" ? (
          <>
            <button className="frame" onClick={() => open("Program.cs")}>
              <ArrowRight /> GET /stations · Program.cs:{ws.debugLine}
            </button>
            <p>Microsoft.AspNetCore.Http.RequestDelegate</p>
            <p>Microsoft.AspNetCore.Server.Kestrel</p>
          </>
        ) : (
          (section === "Watch" ? ws.watches : locals).map((key) => (
            <div key={key} className="variable">
              {key === "stations" && section === "Locals" ? (
                <button onClick={() => expand(!expanded)}>
                  {expanded ? <ChevronDown /> : <ChevronRight />}stations
                </button>
              ) : (
                <span>
                  {section === "Locals" ? key.replace("stations", "") : key}
                </span>
              )}
              <code>
                {Object.hasOwn(values, key) ? values[key] : "Unavailable"}
              </code>
              {section === "Watch" && (
                <button
                  title={"Remove " + key}
                  onClick={() =>
                    update({ watches: ws.watches.filter((k) => k !== key) })
                  }
                >
                  <X />
                </button>
              )}
            </div>
          ))
        )}
      </div>
      {section === "Watch" && (
        <input
          placeholder="Add watch expression"
          value={expression}
          onChange={(e) => setExpression(e.target.value)}
          onKeyDown={(e) => {
            const key = expression.trim();
            if (e.key === "Enter" && key) {
              update({ watches: [...new Set([...ws.watches, key])] });
              setExpression("");
            }
          }}
        />
      )}
      <div className="debugSections">
        {sections.map((s) => (
          <button
            key={s}
            aria-pressed={section === s}
            onClick={() => select(s)}
          >
            {s}
          </button>
        ))}
      </div>
    </div>
  );
}
