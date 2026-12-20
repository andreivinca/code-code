import { Bug, X, Plus, SquareTerminal } from "lucide-react";
import { useDemo } from "../state";
export function TerminalTabs() {
  const {
    ws: { terminal, terminals, showDebug, debugLine },
    update,
    setTerminal,
  } = useDemo();
  return (
    <div className="tabs">
      {debugLine !== 0 && (
        <div className={showDebug ? "tab active" : "tab"}>
          <button onClick={() => update({ showDebug: true })}>
            <Bug />
            Debug
          </button>
        </div>
      )}
      {terminals.map((_, i) => (
        <div
          key={i}
          className={!showDebug && i === terminal ? "tab active" : "tab"}
        >
          <button onClick={() => update({ terminal: i, showDebug: false })}>
            <SquareTerminal />
            Terminal {i || ""}
          </button>
          <button
            title="Close terminal"
            onClick={() =>
              terminals.length === 1
                ? setTerminal(false)
                : update({
                    terminals: terminals.filter((_, j) => i !== j),
                    terminal: 0,
                  })
            }
          >
            <X />
          </button>
        </div>
      ))}
      <button
        title="New terminal"
        onClick={() =>
          update({
            terminal: terminals.length,
            showDebug: false,
            terminals: [...terminals, ""],
          })
        }
      >
        <Plus />
      </button>
    </div>
  );
}
