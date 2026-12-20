import {
  ChevronDown,
  ChevronRight,
  Crosshair,
  File,
  RefreshCw,
} from "lucide-react";
import { useState } from "react";
import { useDemo } from "../state";
import { FileTree } from "./FileTree";
import { projects } from "../data";
import { ProjectIcon } from "../projects/ProjectIcon";

export function Explorer() {
  const { ws, project, open, update } = useDemo();
  const [view, setView] = useState("Explorer");
  const [query, search] = useState("");
  const paths = Object.keys(ws.files);
  function toggle(key: string) {
    update({
      folders: ws.folders.includes(key)
        ? ws.folders.filter((k) => k !== key)
        : [...ws.folders, key],
    });
  }
  function reveal() {
    const parts = ws.active.split("/");
    update({
      folders: [
        "",
        ...parts.slice(1).map((_, i) => parts.slice(0, i + 1).join("/") + "/"),
      ],
    });
    requestAnimationFrame(() =>
      document
        .querySelector(".row.selected")
        ?.scrollIntoView({ block: "nearest" }),
    );
  }
  const results = paths.filter((p) =>
    view === "Search"
      ? (p + " " + ws.files[p]).toLowerCase().includes(query.toLowerCase())
      : ws.files[p] !== projects[project][p],
  );
  return (
    <>
      <div className="head views">
        {["Explorer", "Search", "Changes"].map((v) => (
          <button
            key={v}
            className={view === v ? "current" : ""}
            onClick={() => setView(v)}
          >
            {v}
          </button>
        ))}
      </div>
      {view === "Explorer" ? (
        <>
          <div className="head actions">
            <button title="Reveal active file" onClick={reveal}>
              <Crosshair />
            </button>
            <button
              title="Reset tree"
              onClick={() => update({ folders: [""] })}
            >
              <RefreshCw />
            </button>
          </div>
          <div className="scroll">
            <button className="row" onClick={() => toggle("")}>
              {ws.folders.includes("") ? <ChevronDown /> : <ChevronRight />}
              <ProjectIcon name={project} />
              {project}
            </button>
            {ws.folders.includes("") && <FileTree />}
          </div>
        </>
      ) : (
        <>
          {view === "Search" && (
            <input
              className="head"
              placeholder="Search files and code"
              value={query}
              onChange={(e) => search(e.target.value)}
            />
          )}
          <div className="scroll">
            {results.map((p) => (
              <button className="row" key={p} onClick={() => open(p)}>
                <File />
                <span>{p}</span>
                {view === "Changes" && <em>M</em>}
              </button>
            ))}
            {!results.length && (
              <p>{view === "Search" ? "No results" : "No changes"}</p>
            )}
          </div>
        </>
      )}
    </>
  );
}
