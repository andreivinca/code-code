import { useState } from "react";
import { Search } from "lucide-react";
export const keys: Record<string, Record<string, string>> = {
  "Projects & files": {
    "Ctrl+Shift+P": "Open the command palette",
    "Ctrl+Shift+O": "Open a solution",
    "Ctrl+O": "Open a file",
    "Ctrl+P": "Go to file",
    "Ctrl+S": "Save",
    "Ctrl+Shift+S": "Save all",
    "Ctrl+F4": "Close the current tab",
    "Alt+1 … Alt+9": "Switch to a numbered project",
    "Alt+Up / Alt+Down": "Select the previous or next machine",
    "Ctrl+Shift+E": "Show Solution Explorer",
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
    F12: "Go to definition",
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
    "Ctrl+N": "Start a new thread",
    "Ctrl+Tab": "Next active thread",
    "Ctrl+Shift+Tab": "Previous active thread",
    "Ctrl+Enter": "Steer the running turn",
    "Ctrl+.": "Stop the agent",
    "Ctrl+F": "Search the conversation",
    "Ctrl+Alt+`": "Toggle Lead",
    "Ctrl+`": "Toggle terminal",
    "Ctrl+Shift+`": "New terminal",
    "Ctrl+Shift+C": "Copy terminal selection",
  },
  SQL: {
    "F5 / Ctrl+Enter": "Execute the selection or full query",
    "Enter / F2": "Edit a grid cell",
    "Ctrl+0": "Set a cell to NULL",
    "Ctrl+A": "Select all rows",
    "Ctrl+C": "Copy selected rows or cell",
    Delete: "Delete selected rows",
  },
};
export function Shortcuts() {
  const [query, filter] = useState("");
  const matches = Object.entries(keys)
    .map(([group, items]) => ({
      group,
      rows: Object.entries(items).filter(([key, action]) =>
        (group + key + action)
          .toLowerCase()
          .replaceAll(" ", "")
          .includes(query.toLowerCase().replaceAll(" ", "")),
      ),
    }))
    .filter((item) => item.rows.length);
  return (
    <>
      <label className="filter">
        <Search />
        <input
          placeholder="Filter by key or action"
          value={query}
          onChange={(e) => filter(e.target.value)}
        />
      </label>
      <p>
        On macOS, use <kbd>Cmd</kbd> in place of <kbd>Ctrl</kbd> for letter
        shortcuts.
      </p>
      {!matches.length && <p>No shortcuts found. Try “debug” or “F5”.</p>}
      {matches.map(({ group, rows }) => (
        <section key={group}>
          <h2>{group}</h2>
          {rows.map(([key, action]) => (
            <div className="keyRow" key={key}>
              <span>{action}</span>
              <kbd>{key}</kbd>
            </div>
          ))}
        </section>
      ))}
    </>
  );
}
