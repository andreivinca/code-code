import { FilterList, type Groups } from "./FilterList";
export const keys: Groups = {
  Panels: {
    "Alt+M": "Go to Lead",
    "Alt+P": "Go to Projects",
    "Alt+C": "Go to Chat",
    "Alt+E": "Go to the editor",
    "Alt+T": "Go to the terminals",
    "Alt+R": "Go to the right panel",
    "Alt+H / Alt+J / Alt+K / Alt+L":
      "Go to the panel to the left, below, above or to the right",
    "Alt+Shift+H / J / K / L":
      "Move the edge of the current panel left, down, up or right",
    "Ctrl+PageDown / Ctrl+PageUp": "Next or previous tab of the current panel",
  },
  "Projects & files": {
    "Ctrl+Shift+P / F1 / Alt+X": "Open the command palette",
    "Ctrl+Shift+O": "Open a solution",
    "Ctrl+O": "Open a file",
    "Ctrl+P": "Go to file",
    "Ctrl+S": "Save",
    "Ctrl+Shift+S": "Save all",
    "Ctrl+F4": "Close the current tab",
    "Alt+1 … Alt+9": "Switch to a numbered project",
    "Alt+Up / Alt+Down": "Select the previous or next machine",
    "Ctrl+Shift+E": "Show Solution Explorer",
    Enter: "Open the file selected in Explorer",
    "Ctrl+[": "Reveal the current file in Explorer",
    "Ctrl+Alt+B": "Toggle the right panel",
    F2: "Rename the selected file",
    "Ctrl+C / Ctrl+V": "Copy or paste a file in Explorer",
    Delete: "Delete the selected file",
  },
  "Editor & search": {
    "Ctrl+F": "Find in the current file or diff",
    "Ctrl+H": "Show replace controls",
    "Ctrl+Shift+F": "Find in files",
    "F4 / Shift+F4": "Next or previous search result",
    "F12 / Ctrl+click": "Go to definition",
    "Ctrl+F12": "Go to implementation",
    "Shift+F12": "Find references",
    "Alt+Left / Alt+Right": "Navigate back or forward",
    "Ctrl+Shift+G": "Show Git changes",
  },
  "Build & debug": {
    "Ctrl+Shift+B": "Build the solution",
    F5: "Start debugging or continue",
    "Ctrl+F5": "Run without debugging",
    "Shift+F5": "Stop",
    "Ctrl+Shift+F5": "Restart",
    F9: "Toggle breakpoint",
    F10: "Step over",
    F11: "Step into",
    "Shift+F11": "Step out",
  },
  "Agents & terminal": {
    "Ctrl+N / Alt+N": "Start a new thread",
    "Alt+S": "List the active threads",
    "Ctrl+Tab": "Next active thread",
    "Ctrl+Shift+Tab": "Previous active thread",
    "Ctrl+Enter": "Steer the running turn or approve a request once",
    "Ctrl+Shift+Enter": "Approve a request for the session",
    "Ctrl+Shift+Backspace": "Deny a request",
    "Ctrl+.": "Stop the agent",
    "Ctrl+F": "Search the conversation",
    "Ctrl+Alt+`": "Toggle Lead",
    "Ctrl+`": "Toggle terminal",
    "Ctrl+Shift+` / Alt+Shift+T": "New terminal",
    "Ctrl+Shift+C": "Copy terminal selection",
  },
  SQL: {
    "F5 / Ctrl+Enter": "Execute the selection or full query",
    "Enter / F2": "Edit a grid cell",
    "Ctrl+0": "Set a cell to NULL",
    "Ctrl+A": "Select all rows",
    "Ctrl+C": "Copy selected rows or cell",
    "Ctrl+V": "Paste rows or a cell in an edited grid",
    Escape: "Give up the added row",
    Delete: "Delete selected rows",
  },
};
export function Shortcuts() {
  return (
    <FilterList
      groups={keys}
      placeholder="Filter by key or action"
      empty="No shortcuts found. Try “debug” or “F5”."
      row={(key, action) => (
        <div className="keyRow" key={key}>
          <span>{action}</span>
          <kbd>{key}</kbd>
        </div>
      )}
    >
      <p>
        On macOS, use <kbd>Cmd</kbd> in place of <kbd>Ctrl</kbd> and{" "}
        <kbd>Ctrl+Option</kbd> in place of <kbd>Alt</kbd> for letter shortcuts.
      </p>
      <p>
        Going to a hidden panel shows it. Press the same keys again to hide it.
        The Panels shortcuts also work in the terminal UI.
      </p>
    </FilterList>
  );
}
