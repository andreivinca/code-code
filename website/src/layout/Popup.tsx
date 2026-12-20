import { ThreadPalette } from "./ThreadPalette";
import { Check, SquareTerminal } from "lucide-react";
import { AddProjectMenu } from "../projects/AddProject";
import { useDemo, panels } from "../state";
export function Popup() {
  const {
    menu,
    popup,
    toggle,
    visible,
    toggleTerminal,
    isSql,
    resetLayout,
    update,
  } = useDemo();
  if (!menu) return null;
  if (menu === "threads") return <ThreadPalette />;
  return (
    <>
      <div className="dismiss" onClick={() => popup("")} />
      {typeof menu === "object" ? (
        <AddProjectMenu {...menu} />
      ) : (
        <div className={"popup " + menu}>
          {menu === "menu" ? (
            <>
              {panels.map((p) => (
                <button key={p} onClick={() => toggle(p)}>
                  {isSql && p === "Explorer" ? "Databases" : p}
                  {visible.includes(p) && <Check />}
                </button>
              ))}
              {!isSql && (
                <button onClick={toggleTerminal}>
                  <SquareTerminal />
                  Terminal
                </button>
              )}
              <button onClick={resetLayout}>Reset layout</button>
            </>
          ) : (
            ["main", "feature/mobile", "release"].map((b) => (
              <button
                key={b}
                onClick={() => {
                  update({ branch: b });
                  popup("");
                }}
              >
                {b}
              </button>
            ))
          )}
        </div>
      )}
    </>
  );
}
