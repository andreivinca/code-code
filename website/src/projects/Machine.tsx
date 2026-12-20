import { ChevronDown, ChevronRight, Crown, Monitor } from "lucide-react";
import type { ReactNode } from "react";
import type { RemoteMachine } from "../data";
import { useDemo } from "../state";
import { AddProjectButton } from "./AddProject";
export function Machine({
  name,
  searching,
  children,
}: {
  name: RemoteMachine;
  searching: boolean;
  children: ReactNode;
}) {
  const { expanded, expand, showLead } = useDemo();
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
        <AddProjectButton machine={name} title={"Open project on " + name} />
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
