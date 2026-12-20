import { useState } from "react";
import { Plus } from "lucide-react";
import { Chat } from "./Chat";
import { catalog } from "../data";
import { useDemo } from "../state";
export function Lead() {
  const { focused, project, ws } = useDemo();
  const [threads, setThreads] = useState<Record<string, number>>({});
  const lead = threads[focused] ?? 0;
  function select(index: number) {
    setThreads({ ...threads, [focused]: index });
  }
  return (
    <Chat
      lead
      project={focused}
      file={catalog[project].machine === focused ? ws.active : ""}
      thread={String(lead)}
      header={
        <div className="head leadHead">
          <button
            title="Lead history"
            onClick={() => select(Math.max(0, lead - 1))}
          >
            <i className="dot" />
          </button>
          <button title="New Lead thread" onClick={() => select(lead + 1)}>
            <Plus />
          </button>
          <span title={focused}>
            {focused === "local" ? "New thread" : focused}
          </span>
        </div>
      }
    />
  );
}
