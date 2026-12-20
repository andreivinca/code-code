import {
  Pause,
  Square,
  Bot,
  Bug,
  ChevronDown,
  Menu,
  Play,
  Plus,
} from "lucide-react";
import { ProjectIcon } from "../projects/ProjectIcon";
import { FileTabs } from "../editor/FileTabs";
import { useDemo } from "../state";
export function Toolbar() {
  const {
    visible,
    mobile,
    ws,
    debugAt,
    menu,
    popup,
    toggle,
    newThread,
    mode,
    setMode,
    project,
    isSql,
    database,
    launch,
  } = useDemo();
  const editor = visible.includes("Editor");
  return (
    <div className="top">
      <div className="aiBar">
        <button title="Menu" onClick={() => popup(menu ? "" : "menu")}>
          <Menu />
        </button>
        <span>code-code</span>
        <button className="purple" title="Chat" onClick={() => toggle("Chat")}>
          <Bot />1
        </button>
        <button
          className="threadSwitch"
          title="All threads"
          aria-haspopup="dialog"
          aria-expanded={menu === "threads"}
          onClick={() => popup("threads")}
        >
          {Array.from({ length: 5 }, (_, i) => (
            <i key={i} className={i ? "dot outline" : "dot"} />
          ))}
        </button>
        <button className="plus" title="New thread" onClick={newThread}>
          <Plus />
        </button>
      </div>
      <div className="ideBar">
        {editor && <FileTabs />}
        {isSql &&
          editor &&
          (database.pending !== null ? (
            <button
              title="Stop query"
              className="debugStop"
              onClick={database.stop}
            >
              <Square /> Stop
            </button>
          ) : (
            <button
              title="Run query (Ctrl+Enter or F5)"
              disabled={!ws.active}
              className="run"
              onClick={() => launch()}
            >
              <Play /> Run
            </button>
          ))}
        {!isSql && (editor || (!mobile && visible.includes("Explorer"))) && (
          <>
            <button
              className="config"
              onClick={() => setMode(mode === "Debug" ? "Release" : "Debug")}
            >
              <ProjectIcon name={project} />
              <span className="projectName">{project}</span>
              <span className="configMode">{mode}</span>
              <ChevronDown />
            </button>
            {ws.debugLine !== 0 ? (
              <>
                <button
                  title={ws.debugLine > 0 ? "Continue" : "Pause"}
                  className="run"
                  onClick={() => launch(true)}
                >
                  {ws.debugLine > 0 ? <Play /> : <Pause />}
                </button>
                <button
                  title="Stop debugging"
                  className="debugStop"
                  onClick={() => debugAt(0)}
                >
                  <Square />
                </button>
              </>
            ) : (
              <>
                <button title="Run" className="run" onClick={() => launch()}>
                  <Play />
                </button>
                <button
                  title="Debug"
                  className="run"
                  onClick={() => launch(true)}
                >
                  <Bug />
                </button>
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}
