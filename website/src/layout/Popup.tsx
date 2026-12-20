import { ThreadPalette } from "./ThreadPalette";
import { Check, SquareTerminal } from "lucide-react";
import { projectsOn } from "../data";
import { useDemo, panels } from "../state";
export function Popup() {
  const {
    menu,
    popup,
    toggle,
    visible,
    toggleTerminal,
    resetLayout,
    update,
    choose,
  } = useDemo();
  if (!menu) return null;
  if (menu === "threads") return <ThreadPalette />;
  return (
    <>
      <div className="dismiss" onClick={() => popup("")} />
      <div
        className={"popup " + (typeof menu === "string" ? menu : "projects")}
      >
        {menu === "menu" ? (
          <>
            {panels.map((p) => (
              <button key={p} onClick={() => toggle(p)}>
                {p}
                {visible.includes(p) && <Check />}
              </button>
            ))}
            <button onClick={toggleTerminal}>
              <SquareTerminal />
              Terminal
            </button>
            <button onClick={resetLayout}>Reset layout</button>
          </>
        ) : menu === "branch" ? (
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
        ) : (
          projectsOn(menu.projects).map((n) => (
            <button
              key={n}
              onClick={() => {
                choose(n);
              }}
            >
              {n}
            </button>
          ))
        )}
      </div>
    </>
  );
}
