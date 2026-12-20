import { ChevronDown, GitBranch } from "lucide-react";
import { Chat } from "./Chat";
import { useDemo } from "../state";
export function ProjectChat() {
  const { project, ws, popup, isSql } = useDemo();
  return (
    <Chat
      project={project}
      thread={ws.thread}
      file={ws.active}
      header={
        <div className="head chatHead">
          <span>{ws.thread}</span>
          {!isSql && (
            <button onClick={() => popup("branch")}>
              <GitBranch />
              {ws.branch}
              <ChevronDown />
            </button>
          )}
        </div>
      }
    />
  );
}
