import { useLayoutEffect, useRef } from "react";
import { X, File } from "lucide-react";
import { basename, projects } from "../data";
import { useDemo } from "../state";
export function FileTabs() {
  const { ws, project, open, update } = useDemo();
  const strip = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    // Scroll only the tab strip. The host page may embed the IDE below a guide.
    const element = strip.current!;
    const active = element.querySelector(".active")?.getBoundingClientRect();
    if (!active) return;
    const bounds = element.getBoundingClientRect();
    if (active.left < bounds.left)
      element.scrollLeft += active.left - bounds.left;
    else if (active.right > bounds.right)
      element.scrollLeft += active.right - bounds.right;
  }, [project, ws.active]);
  return (
    <div ref={strip} className="tabs">
      {ws.tabs.map((path) => (
        <div
          key={path}
          className={"tab " + (path === ws.active ? "active" : "")}
        >
          <button title={path} onClick={() => open(path)}>
            <File />
            {basename(path)}
            {projects[project][path] !== ws.files[path] ? " •" : ""}
          </button>
          <button
            title={"Close " + path}
            onClick={() => {
              const tabs = ws.tabs.filter((p) => p !== path);
              update({
                tabs,
                active: ws.active === path ? tabs.at(-1) || "" : ws.active,
              });
            }}
          >
            <X />
          </button>
        </div>
      ))}
    </div>
  );
}
