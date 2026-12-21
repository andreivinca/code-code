import { Plus } from "lucide-react";
import { useLayoutEffect, useRef } from "react";
import type { MachineName } from "../data";
import { useDemo, type ProjectMenu } from "../state";

export function AddProjectButton({
  machine,
  title = "Add Project",
}: {
  machine: MachineName;
  title?: string;
}) {
  const { menu, popup } = useDemo();
  const open = typeof menu === "object" && menu.machine === machine;
  return (
    <button
      className="addProject"
      title={title}
      aria-haspopup="menu"
      aria-expanded={open}
      onClick={(event) =>
        popup(open ? "" : { machine, anchor: event.currentTarget })
      }
    >
      <Plus />
    </button>
  );
}

export function AddProjectMenu({ machine, anchor }: ProjectMenu) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const menu = ref.current!;
    function position() {
      const { left, top, bottom } = anchor.getBoundingClientRect();
      const maxLeft = window.innerWidth - menu.offsetWidth - 4;
      const maxTop = window.innerHeight - menu.offsetHeight - 4;
      const y = bottom + 2 <= maxTop ? bottom + 2 : top - menu.offsetHeight - 2;
      menu.style.left = Math.max(4, Math.min(left - 1, maxLeft)) + "px";
      menu.style.top = Math.max(4, y) + "px";
    }
    position();
    window.addEventListener("resize", position);
    return () => window.removeEventListener("resize", position);
  }, [anchor]);

  return (
    <div
      ref={ref}
      className="popup projects"
      role="menu"
      aria-label="Add Project"
    >
      <button role="menuitem" disabled>
        Open .net Solution...
      </button>
      <button role="menuitem" disabled>
        Open Folder...
      </button>
      <button role="menuitem" disabled>
        Add SQL Server...
      </button>
      {machine === "local" && (
        <>
          <hr />
          <button role="menuitem" disabled>
            Add Remote code-code Machine...
          </button>
        </>
      )}
    </div>
  );
}
