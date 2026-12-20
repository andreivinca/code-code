import { createContext, useContext, useState, useEffect } from "react";
import {
  apiProject,
  catalog,
  initialProject,
  remoteMachines,
  projects,
  projectsOn,
  sqlProject,
  workspace,
  type MachineName,
  type RemoteMachine,
  type Workspace,
} from "./data";
import { useDatabase } from "./sql/useDatabase";
export const panels = [
  "Lead",
  "Projects",
  "Chat",
  "Editor",
  "Explorer",
] as const;
export type Panel = (typeof panels)[number];
export type ProjectMenu = { machine: MachineName; anchor: HTMLButtonElement };
type Menu = "" | "menu" | "branch" | "threads" | ProjectMenu;

const params = new URLSearchParams(location.search);
const debugPreview = params.has("debug");
const sqlPreview = !debugPreview && params.has("sql");
const compact = matchMedia("(max-width: 899px)");
function initialPanels(mobile: boolean): Panel[] {
  if (mobile) return [debugPreview || sqlPreview ? "Editor" : "Chat"];
  if (debugPreview || sqlPreview)
    return panels.filter((panel) => panel !== "Lead");
  if (params.has("chat")) return ["Projects", "Chat", "Explorer"];
  return [...panels];
}
const names = Object.keys(projects);
const toggleItem = <T>(all: T[], item: T) =>
  all.includes(item) ? all.filter((x) => x !== item) : [...all, item];

export function useDemoState() {
  const [mobile, setMobile] = useState(compact.matches);
  const [visible, show] = useState(() => initialPanels(mobile));
  const [terminal, setTerminal] = useState(true);
  const [menu, popup] = useState<Menu>("");
  const [project, select] = useState(() =>
    debugPreview ? apiProject : sqlPreview ? sqlProject : initialProject,
  );
  const isSql = project === sqlProject;
  const database = useDatabase(isSql);
  const [spaces, setSpaces] = useState(() =>
    Object.fromEntries(names.map((n) => [n, workspace(n)])),
  );
  const ws = spaces[project];
  function update(patch: Partial<Workspace>) {
    setSpaces((s) => ({ ...s, [project]: { ...s[project], ...patch } }));
  }
  const [expanded, expand] = useState([...names, ...remoteMachines]);

  const [position, setPosition] = useState("Ln: 1   Ch: 1");
  const [mode, setMode] = useState("Debug");
  const [extra, addThread] = useState<Record<string, string[]>>({});
  const [focused, focus] = useState<MachineName>("local");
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
  function showLead(machine: RemoteMachine) {
    focus(machine);
    const [first] = projectsOn(machine);
    if (catalog[project].machine !== machine && first) select(first);
    reveal("Lead");
  }
  function backToLocal() {
    // The local tree still contains the active remote project.
    focus("local");
  }
  function toggle(panel: Panel) {
    popup("");
    if (mobile) show([panel]);
    else if (visible.length === 1 && visible.includes(panel)) show([...panels]);
    else show(toggleItem(visible, panel));
  }
  function open(path: string, text?: string) {
    update({
      active: path,
      ...(text !== undefined && { files: { ...ws.files, [path]: text } }),
      tabs: ws.tabs.includes(path) ? ws.tabs : [...ws.tabs, path],
    });
    reveal("Editor");
  }
  function newQuery() {
    let number = 1;
    while (ws.tabs.includes(`Query ${number}.sql`)) number++;
    open(`Query ${number}.sql`, "");
  }
  function selectRows(name: string) {
    const tab = `public.${name} · Top 1000.sql`;
    if (ws.tabs.includes(tab)) return open(tab);
    const text = `SELECT *\nFROM public."${name.replaceAll('"', '""')}"\nLIMIT 1000;`;
    open(tab, text);
    database.run(tab, text);
  }
  function closeTab(path: string) {
    const tabs = ws.tabs.filter((p) => p !== path);
    const files = { ...ws.files };
    if (isSql) {
      database.dismiss(path);
      delete files[path];
    }
    update({
      files,
      tabs,
      active: ws.active === path ? tabs.at(-1) || "" : ws.active,
    });
  }
  function debugAt(debugLine: number) {
    if (debugLine) open(catalog[apiProject].entry);
    update({ debugLine, showDebug: debugLine !== 0 });
    setTerminal(true);
  }
  function launch(debug = false) {
    if (isSql) {
      reveal("Editor");
      database.runEditor(ws.active);
      return;
    }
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
      if (!isSql && e.ctrlKey && e.key === "`") {
        e.preventDefault();
        toggleTerminal();
      }
      if (e.ctrlKey && e.key === "b") {
        e.preventDefault();
        toggle("Projects");
      }
      if (
        e.key === "F5" ||
        (isSql &&
          (e.ctrlKey || e.metaKey) &&
          e.key === "Enter" &&
          e.target === database.editor.current)
      ) {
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
    if (name === sqlProject) {
      reveal("Editor");
      if (!mobile) reveal("Explorer");
    }
    popup("");
    const parent = catalog[name].machine;
    expand((prev) => {
      const list = new Set(prev);
      if (parent !== "local") list.add(parent);
      if (thread || !list.has(name)) list.add(name);
      else list.delete(name);
      return [...list];
    });
    if (thread) {
      setSpaces((s) => ({ ...s, [name]: { ...s[name], thread } }));
      reveal("Chat");
    } else if (name !== sqlProject) {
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
    isSql,
    database,
    newQuery,
    selectRows,
    closeTab,
    ws,
    update,
    expanded,
    expand,
    position,
    setPosition,
    mode,
    setMode,
    projectThreads,
    focused,
    showLead,
    backToLocal,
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
