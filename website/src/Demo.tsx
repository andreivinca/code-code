import { DemoContext, panels, useDemoState } from "./state";
import { Pane } from "./layout/Pane";
import { StatusBar } from "./layout/StatusBar";
import { Toolbar } from "./layout/Toolbar";
import { Popup } from "./layout/Popup";
import { Projects } from "./projects/Projects";
import { Lead } from "./chat/Lead";
import { ProjectChat } from "./chat/ProjectChat";
import { Editor } from "./editor/Editor";
import { Explorer } from "./explorer/Explorer";
import { Databases } from "./sql/Databases";
const defaultWeights = {
  Lead: 200,
  Projects: 343,
  Chat: 448,
  Editor: 192,
  Explorer: 228,
};
const chatWeights = { ...defaultWeights, Projects: 242, Chat: 723 };
const leadAndChatWeights = {
  ...chatWeights,
  Chat: chatWeights.Chat - chatWeights.Lead,
};
const debugWeights = {
  Lead: 165,
  Projects: 276,
  Chat: 301,
  Editor: 447,
  Explorer: 222,
};
export function Demo() {
  const state = useDemoState();
  const { visible, widths } = state;
  const editorLayout =
    state.ws.debugLine || state.isSql ? debugWeights : defaultWeights;
  const chatLayout = visible.includes("Lead")
    ? leadAndChatWeights
    : chatWeights;
  const weights = visible.includes("Editor") ? editorLayout : chatLayout;
  const split =
    visible.some((p) => p === "Editor" || p === "Explorer") &&
    visible.some((p) => p === "Chat" || p === "Projects" || p === "Lead");
  const gridTemplateColumns = panels
    .map((p) => (visible.includes(p) ? `${widths[p] ?? weights[p]}fr` : "0px"))
    .join(" ");
  return (
    <DemoContext.Provider value={state}>
      <main className={split ? "split" : ""} style={{ gridTemplateColumns }}>
        <Toolbar />
        <Popup />
        <article>
          <Pane name="Lead">
            <Lead />
          </Pane>
          <Pane name="Projects">
            <Projects />
          </Pane>
          <Pane name="Chat">
            <ProjectChat />
          </Pane>
          <Pane name="Editor">
            <Editor />
          </Pane>
          <Pane name="Explorer">
            {state.isSql ? <Databases /> : <Explorer />}
          </Pane>
        </article>
        <StatusBar />
      </main>
    </DemoContext.Provider>
  );
}
