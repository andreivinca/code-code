import { ChevronDown, ChevronRight, Crown, Monitor, Plus } from "lucide-react";
import type { ReactNode } from "react";
import { useDemo } from "../state";
export function Machine({
  name: n,
  filter,
  children,
}: {
  name: string;
  filter: string;
  children: ReactNode;
}) {
  const { expanded, expand, focus, reveal, popup } = useDemo();
  const active = expanded.includes(n);
  return (
    <>
      <div className="machine">
        <Monitor />
        <i />
        {n}
        <span className="spacer" />
        {!active && (
          <button onClick={() => expand([...expanded, n])}>Reconnect</button>
        )}
        <button
          title={"Show Lead on " + n}
          onClick={() => {
            focus(n);
            reveal("Lead");
          }}
        >
          <Crown />
        </button>
        <button title="Open project" onClick={() => popup("projects")}>
          <Plus />
        </button>
        <button
          title={"Toggle " + n}
          onClick={() =>
            expand(
              active ? expanded.filter((item) => item !== n) : [...expanded, n],
            )
          }
        >
          {active ? <ChevronDown /> : <ChevronRight />}
        </button>
      </div>
      {(active || filter) && <div className="nested">{children}</div>}
    </>
  );
}
