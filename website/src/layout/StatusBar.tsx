import { catalog } from "../data";
import type { Panel } from "../state";
import {
  Crown,
  Database,
  Files,
  FolderTree,
  LoaderCircle,
  MessagesSquare,
  Plug,
  SquareCode,
} from "lucide-react";

import { useDemo, panels } from "../state";
export function StatusBar() {
  const { visible, toggle, position, project, isSql } = useDemo();
  const icons = [
    Crown,
    FolderTree,
    MessagesSquare,
    SquareCode,
    isSql ? Database : Files,
  ];
  function control(p: Panel) {
    const Icon = icons[panels.indexOf(p)];
    return (
      <button
        key={p}
        title={isSql && p === "Explorer" ? "Databases" : p}
        aria-pressed={visible.includes(p)}
        onClick={() => toggle(p)}
      >
        <Icon />
      </button>
    );
  }

  return (
    <footer>
      <div className="aiBar">
        {control("Lead")}
        {control("Projects")}
        {control("Chat")}
        <span>
          <Plug />
          MCP 47811
        </span>
      </div>
      <div className="ideBar">
        <div className="spacer" />
        <span>
          <LoaderCircle />
          {catalog[project].label} · {project}
        </span>
        {visible.includes("Editor") && <span>{position} LF UTF-8</span>}
        {control("Editor")}
        {control("Explorer")}
      </div>
    </footer>
  );
}
