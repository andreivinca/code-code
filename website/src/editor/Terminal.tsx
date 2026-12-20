import { useState, useEffect, useRef } from "react";
import { catalog, homeDirectory, projects } from "../data";
import { DebugPanel } from "./DebugPanel";
import { TerminalTabs } from "./TerminalTabs";
import { useDemo } from "../state";

const shellPrompt = "$ ";

export function Terminal() {
  const { ws, project, update } = useDemo();
  const machine = catalog[project].machine;
  const [input, setInput] = useState("");
  const log = useRef<HTMLDivElement>(null);
  const { terminals, terminal } = ws;
  useEffect(() => {
    if (log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [terminal, terminals, ws.showDebug]);
  function submit() {
    const cmd = input.trim();
    const commands: Record<string, string> = {
      help: [
        "ls",
        "pwd",
        "cat <file>",
        "git status",
        ...Object.keys(catalog[project].commands),
        "clear",
      ].join(" · "),
      ls: Object.keys(ws.files).join("  "),
      pwd: homeDirectory(machine) + "/Projects/" + project,
      "git status":
        "On branch " +
        ws.branch +
        "\n" +
        (Object.keys(ws.files)
          .filter((p) => ws.files[p] !== projects[project][p])
          .map((p) => "modified: " + p)
          .join("\n") || "Working tree clean"),
      ...catalog[project].commands,
    };
    const output = cmd.startsWith("cat ")
      ? (ws.files[cmd.slice(4)] ?? "File not found")
      : Object.hasOwn(commands, cmd)
        ? commands[cmd]
        : "Demo terminal · type help";
    update({
      terminals: terminals.map((t, i) =>
        i !== terminal
          ? t
          : cmd === "clear"
            ? ""
            : t + shellPrompt + cmd + "\n" + output + "\n",
      ),
    });
    setInput("");
  }
  return (
    <div className="terminal">
      <TerminalTabs />
      {ws.showDebug ? (
        <DebugPanel />
      ) : (
        <div
          className="console"
          ref={log}
          onClick={() => log.current?.querySelector("input")?.focus()}
        >
          {terminals[terminal]}
          <div className="terminalPrompt">
            {shellPrompt}
            <input
              aria-label="Terminal command"
              placeholder="█"
              autoCapitalize="none"
              spellCheck={false}
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") submit();
              }}
            />
          </div>
        </div>
      )}
    </div>
  );
}
