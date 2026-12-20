import { CodeEditor } from "./CodeEditor";
import { Terminal } from "./Terminal";
import { Database, Plus } from "lucide-react";
import { QueryResults } from "../sql/QueryResults";
import { useDemo } from "../state";
export function Editor() {
  const {
    project,
    ws,
    update,
    setPosition,
    terminal,
    database,
    isSql,
    newQuery,
  } = useDemo();
  if (isSql && !ws.active)
    return (
      <div className="empty">
        <button onClick={newQuery}>
          <Plus /> New Query
        </button>
      </div>
    );
  return (
    <>
      {isSql && (
        <div className="head queryBar">
          <Database /> postgres
          <span className="spacer" />
          <small>Ctrl+Enter</small>
          <button title="New query tab" onClick={newQuery}>
            <Plus />
          </button>
        </div>
      )}
      <CodeEditor
        key={project + ws.active}
        ws={ws}
        update={update}
        position={setPosition}
        queryEditor={isSql ? database.editor : undefined}
      />
      {isSql ? (
        <QueryResults key={ws.active} />
      ) : (
        terminal && <Terminal key={project} />
      )}
    </>
  );
}
