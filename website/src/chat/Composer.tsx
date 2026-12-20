import {
  ArrowUp,
  ChevronDown,
  Paperclip,
  Square,
  WandSparkles,
} from "lucide-react";
import { useState } from "react";
import claude from "../../../crates/agent-chat/chat-ui/assets/brand/claude.svg";
import openai from "../../../crates/agent-chat/chat-ui/assets/brand/openai.svg";
export function Composer({
  working,
  lead,
  file,
  text,
  setText,
  onSend,
  onStop,
}: {
  working: boolean;
  lead: boolean;
  file: string;
  text: string;
  setText: (text: string) => void;
  onSend: (prompt: string, answer: string) => void;
  onStop: () => void;
}) {
  const [attached, attach] = useState(false);
  const [model, setModel] = useState(lead ? "Opus 5.5" : "GPT-6.3-Astra");
  const [auto, setAuto] = useState(true);
  function send() {
    if (!text.trim()) return;
    const answer =
      !lead && file.endsWith(".sql")
        ? "Run the query with Ctrl+Enter. Open Databases to inspect the tables or choose one to preview its rows."
        : /test|build|run/i.test(text)
          ? "Simulated build completed. Open Terminal and type help to try more commands."
          : file
            ? "You’re viewing " +
              file +
              ". Edit the file, then open Changes to review your edits."
            : "Open a file from Explorer to try the editor.";
    onSend(text + (attached ? " · " + file : ""), answer);
    attach(false);
  }
  return (
    <div className="composer">
      {attached && <button onClick={() => attach(false)}>{file} ×</button>}
      <textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            send();
          }
        }}
        placeholder={
          "Ask " +
          (lead ? "Claude" : "Codex") +
          " to build, fix or explain something…"
        }
      />
      <div className="tools">
        <button
          title={attached ? "Remove file" : "Attach active file"}
          disabled={!file}
          onClick={() => attach(!attached)}
        >
          <Paperclip />
        </button>
        <label>
          <img src={model.startsWith("Opus") ? claude : openai} />
          {model}
          <ChevronDown />
          <select
            aria-label="Model"
            value={model}
            onChange={(e) => setModel(e.target.value)}
          >
            <option>Opus 5.5</option>
            <option>GPT-6.3-Astra</option>
          </select>
        </label>
        {!lead && (
          <button onClick={() => setAuto(!auto)}>
            <WandSparkles />
            {auto ? "Auto" : "Ask"}
            <ChevronDown />
          </button>
        )}
        <span className="spacer" />
        {working && !text && <small>Ctrl+. to stop</small>}
        {working && !text ? (
          <button className="send stop" title="Stop" onClick={() => onStop()}>
            <Square />
          </button>
        ) : (
          <button className="send" title="Send" onClick={send}>
            <ArrowUp />
          </button>
        )}
      </div>
    </div>
  );
}
