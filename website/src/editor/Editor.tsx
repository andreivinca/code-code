import { CodeEditor } from "./CodeEditor";
import { Terminal } from "./Terminal";
import { useDemo } from "../state";
export function Editor() {
  const { project, ws, update, setPosition, terminal } = useDemo();
  return (
    <>
      <CodeEditor
        key={project + ws.active}
        ws={ws}
        update={update}
        position={setPosition}
      />
      {terminal && <Terminal key={project} />}
    </>
  );
}
