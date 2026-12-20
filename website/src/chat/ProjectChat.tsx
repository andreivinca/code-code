import { ChevronDown, GitBranch } from "lucide-react";
import { Chat } from "./Chat";
import { useDemo } from "../state";
export function ProjectChat() {
  const { project, ws, conversation, popup } = useDemo();
  return (
    <Chat
      key={project + ws.thread}
      {...conversation(project + ws.thread)}
      project={project}
      thread={ws.thread}
      file={ws.active}
      header={
        <div className="head chatHead">
          <span>{ws.thread}</span>
          <button onClick={() => popup("branch")}>
            <GitBranch />
            {ws.branch}
            <ChevronDown />
          </button>
        </div>
      }
    />
  );
}
