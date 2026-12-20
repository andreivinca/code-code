import { Plus } from "lucide-react";
import { Chat } from "./Chat";
import { useDemo } from "../state";
export function Lead() {
  const { lead, focused, conversation, ws, resetLead } = useDemo();
  return (
    <Chat
      key={lead + focused}
      {...conversation(focused + lead)}
      lead
      project={focused}
      file={ws.active}
      thread=""
      header={
        <div className="head leadHead">
          <button
            title="Lead history"
            onClick={() => resetLead(Math.max(0, lead - 1))}
          >
            <i className="dot" />
          </button>
          <button title="New Lead thread" onClick={() => resetLead(lead + 1)}>
            <Plus />
          </button>
          {focused === "local" ? "New thread" : focused}
        </div>
      }
    />
  );
}
