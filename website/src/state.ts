import { createContext, useContext, useState, useEffect } from "react";
import {
  apiProject,
  catalog,
  initialProject,
  remoteMachine,
  projects,
  workspace,
  type Workspace,
} from "./data";
import type { Conversation } from "./chat/Chat";
export const panels = [
  "Lead",
  "Projects",
  "Chat",
  "Editor",
  "Explorer",
] as const;
export type Panel = (typeof panels)[number];

const params = new URLSearchParams(location.search);
const debugPreview = params.has("debug");
const compact = matchMedia("(max-width: 899px)");
function initialPanels(mobile: boolean): Panel[] {
  if (mobile) return [debugPreview ? "Editor" : "Chat"];
  if (debugPreview) return panels.filter((panel) => panel !== "Lead");
  if (params.has("chat")) return ["Projects", "Chat", "Explorer"];
  return [...panels];
}
export const remoteProjects = [initialProject];
const names = Object.keys(projects);
const toggleItem = <T>(all: T[], item: T) =>
  all.includes(item) ? all.filter((x) => x !== item) : [...all, item];

export function useDemoState() {
  const [mobile, setMobile] = useState(compact.matches);
  const [visible, show] = useState(() => initialPanels(mobile));
  const [terminal, setTerminal] = useState(true);
  const [menu, popup] = useState("");
  const [project, select] = useState(() =>
    debugPreview ? apiProject : initialProject,
  );
  const [spaces, setSpaces] = useState(() =>
    Object.fromEntries(names.map((n) => [n, workspace(n)])),
  );
  const ws = spaces[project];
  function update(patch: Partial<Workspace>) {
    setSpaces((s) => ({ ...s, [project]: { ...s[project], ...patch } }));
  }
  const [expanded, expand] = useState([...names, remoteMachine]);

  const [position, setPosition] = useState("Ln: 1   Ch: 1");
  const [mode, setMode] = useState("Debug");
  const [conversations, setConversations] = useState<
    Record<string, Conversation>
  >({});
  function conversation(id: string) {
    return {
      conversation: conversations[id],
      save: (value: Conversation) =>
        setConversations((c) => ({ ...c, [id]: value })),
    };
  }
  const [lead, resetLead] = useState(0);
  const [extra, addThread] = useState<Record<string, string[]>>({});
  const [focused, focus] = useState("local");
  const [widths, resize] = useState<Record<string, number>>({});
  function resetLayout() {
    show(initialPanels(compact.matches));
    resize({});
    setTerminal(true);
    popup("");
  }
  function reveal(panel: Panel) {
    show((v) => (mobile ? [panel] : v.includes(panel) ? v : [...v, panel]));
  }
  function toggle(panel: Panel) {
    popup("");
    if (mobile) show([panel]);
    else if (visible.length === 1 && visible.includes(panel)) show([...panels]);
    else show(toggleItem(visible, panel));
  }
  function open(path: string) {
    update({
      active: path,
      tabs: ws.tabs.includes(path) ? ws.tabs : [...ws.tabs, path],
    });
    reveal("Editor");
  }
  function debugAt(debugLine: number) {
    if (debugLine) open(catalog[apiProject].entry);
    update({ debugLine, showDebug: debugLine !== 0 });
    setTerminal(true);
  }
  function launch(debug = false) {
    if (project === apiProject && debug) {
      debugAt(ws.debugLine === 0 ? 12 : ws.debugLine < 0 ? 12 : -1);
      return;
    }
    const result = debug
      ? "Paused at " + (ws.active || "main") + ":3\nDebug session finished."
      : "Running " + project + " (" + mode + ")…\nProcess exited with code 0.";
    update({
      terminals: ws.terminals.map((t, i) =>
        i === ws.terminal ? t + result + "\n" : t,
      ),
    });
    setTerminal(true);
    reveal("Editor");
  }
  function toggleTerminal() {
    setTerminal(!terminal || !visible.includes("Editor"));
    reveal("Editor");
    popup("");
  }
  useEffect(() => {
    function change() {
      setMobile(compact.matches);
      resetLayout();
    }
    compact.addEventListener("change", change);
    if (compact.matches !== mobile) change();
    return () => compact.removeEventListener("change", change);
  }, []);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") popup("");
      if (menu === "threads") return;
      if (e.ctrlKey && e.key === ".")
        document.querySelector<HTMLButtonElement>(".Chat .stop")?.click();
      if (e.ctrlKey && e.key === "`") {
        e.preventDefault();
        toggleTerminal();
      }
      if (e.ctrlKey && e.key === "b") {
        e.preventDefault();
        toggle("Projects");
      }
      if (e.key === "F5") {
        e.preventDefault();
        launch(true);
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  useEffect(() => {
    setPosition("Ln: 1   Ch: 1");
  }, [project, ws.active]);
  function choose(name: string, thread?: string) {
    select(name);
    if (spaces[name].debugLine && !thread) {
      setTerminal(true);
      reveal("Editor");
    }
    popup("");
    const parent = remoteProjects.includes(name) ? remoteMachine : null;
    expand((prev) => {
      const list = new Set(prev);
      if (parent) list.add(parent);
      if (thread || menu || !list.has(name)) list.add(name);
      else list.delete(name);
      return [...list];
    });
    if (thread) {
      setSpaces((s) => ({ ...s, [name]: { ...s[name], thread } }));
      reveal("Chat");
    } else {
      if (!spaces[name].debugLine || !mobile) reveal("Explorer");
    }
  }
  function projectThreads(name: string) {
    return [...(extra[name] ?? []), ...Object.keys(catalog[name].chats)];
  }
  function newThread() {
    const list = extra[project] || [],
      title = "New thread " + (list.length + 1);
    addThread({ ...extra, [project]: [title, ...list] });
    choose(project, title);
  }
  return {
    mobile,
    visible,
    resetLayout,
    terminal,
    setTerminal,
    menu,
    popup,
    project,
    ws,
    update,
    expanded,
    expand,
    position,
    setPosition,
    mode,
    setMode,
    conversation,
    lead,
    resetLead,
    projectThreads,
    focused,
    focus,
    widths,
    resize,
    reveal,
    toggle,
    open,
    launch,
    debugAt,
    apiDebugLine: spaces[apiProject].debugLine,
    toggleTerminal,
    choose,
    newThread,
  };
}
export const DemoContext = createContext<ReturnType<
  typeof useDemoState
> | null>(null);
export function useDemo() {
  const state = useContext(DemoContext);
  if (!state) throw new Error("Missing DemoContext");
  return state;
}
