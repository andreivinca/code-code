import { Bug, ChevronDown, ChevronRight } from "lucide-react";
import { apiProject, catalog, featuredThread } from "../data";
import { ProjectIcon } from "./ProjectIcon";
import { useDemo } from "../state";
export function ProjectRow({ name: n }: { name: string }) {
  const { apiDebugLine, projectThreads, project, choose, expanded, ws } =
    useDemo();
  const { label, kind } = catalog[n];
  const list = projectThreads(n);
  return (
    <div key={n}>
      <button
        className={"project " + (project === n ? "selected" : "")}
        onClick={() => choose(n)}
      >
        <i className={"badge " + kind}>
          <ProjectIcon name={n} />
        </i>
        <span className="projectName">{n}</span>
        <span className="spacer" />
        {n === apiProject && apiDebugLine !== 0 ? (
          <span className="debugBadge" title="Debugging">
            <Bug />
            <small>Debugging</small>
          </span>
        ) : (
          <small>{label}</small>
        )}
        {expanded.includes(n) ? <ChevronDown /> : <ChevronRight />}
      </button>
      {expanded.includes(n) &&
        list.map((t) => (
          <button
            key={t}
            className={
              "thread " + (n === project && ws.thread === t ? "selected" : "")
            }
            onClick={() => choose(n, t)}
          >
            <i className={"dot " + (t === featuredThread ? "" : "outline")} />
            <span>{t}</span>
          </button>
        ))}
    </div>
  );
}
