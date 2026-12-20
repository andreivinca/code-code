import {
  ChevronDown,
  ChevronRight,
  File,
  FileCog,
  FileText,
  Folder,
  GitBranch,
} from "lucide-react";
import { useDemo } from "../state";
export function FileTree({
  prefix = "",
  depth = 1,
}: {
  prefix?: string;
  depth?: number;
}) {
  const { ws, open, update } = useDemo();
  const paths = Object.keys(ws.files);
  function toggle(key: string) {
    update({
      folders: ws.folders.includes(key)
        ? ws.folders.filter((k) => k !== key)
        : [...ws.folders, key],
    });
  }
  const names = new Set(
    paths
      .filter((p) => p.startsWith(prefix))
      .map((p) => p.slice(prefix.length).split("/")[0]),
  );
  return Array.from(names, (name) => {
    const path = prefix + name,
      folder = !(path in ws.files),
      key = path + "/",
      expanded = ws.folders.includes(key);
    const Icon = folder
      ? Folder
      : name.endsWith(".md")
        ? FileText
        : name.endsWith(".toml")
          ? FileCog
          : name === ".gitignore"
            ? GitBranch
            : File;
    return (
      <div key={path}>
        <button
          className={"row " + (ws.active === path ? "selected" : "")}
          style={{ paddingLeft: depth * 14 + (folder ? 4 : 19) }}
          onClick={() => (folder ? toggle(key) : open(path))}
          title={path}
        >
          {folder && (expanded ? <ChevronDown /> : <ChevronRight />)}
          <Icon
            className={
              folder
                ? "gold"
                : name === ".gitignore"
                  ? "red"
                  : name.endsWith(".toml")
                    ? "purple"
                    : ""
            }
          />
          <span>{name}</span>
        </button>
        {folder && expanded && <FileTree prefix={key} depth={depth + 1} />}
      </div>
    );
  });
}
