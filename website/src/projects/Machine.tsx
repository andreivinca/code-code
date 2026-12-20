import { ChevronDown, ChevronRight, Crown, Monitor, Plus } from "lucide-react";
import type { ReactNode } from "react";
import type { RemoteMachine } from "../data";
import { useDemo } from "../state";
export function Machine({
  name,
  searching,
  children,
}: {
  name: RemoteMachine;
  searching: boolean;
  children: ReactNode;
}) {
  const { expanded, expand, showLead, popup } = useDemo();
  const open = searching || expanded.includes(name);
  function toggle() {
    expand((items) =>
      items.includes(name) ? items.filter((n) => n !== name) : [...items, name],
    );
  }
  return (
    <>
      <div className="machine">
        <button
          className="machineLabel"
          title={name}
          onClick={toggle}
          aria-expanded={open}
          disabled={searching}
        >
          <Monitor />
          <i />
          <span>{name}</span>
        </button>
        <button title={"Show Lead on " + name} onClick={() => showLead(name)}>
          <Crown />
        </button>
        <button
          title={"Open project on " + name}
          onClick={() => popup({ projects: name })}
        >
          <Plus />
        </button>
        <button
          title={"Toggle " + name}
          onClick={toggle}
          aria-expanded={open}
          disabled={searching}
        >
          {open ? <ChevronDown /> : <ChevronRight />}
        </button>
      </div>
      {open && <div className="nested">{children}</div>}
    </>
  );
}
