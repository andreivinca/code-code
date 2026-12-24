import { FilterList } from "./FilterList";
import { repo } from "./guides";
import { tools } from "./tools";
export function McpTools() {
  return (
    <FilterList
      groups={tools}
      placeholder="Filter by tool or action"
      empty="No tools found. Try “breakpoint” or “git”."
      row={(name, does) => (
        <div className="toolRow" key={name}>
          <code>{name}</code>
          <span>{does}</span>
        </div>
      )}
    >
      <p>
        Most tools take an optional <code>project</code>: its name, Git branch
        or path. Without one they use the project shown in the IDE, or the
        chat’s own project for an agent in the built-in chat. Pass{" "}
        <code>machine</code> to run a tool on another machine, and{" "}
        <code>project: "@lead"</code> to reach a machine’s Lead with the chat
        tools.
      </p>
      <p>
        UI tools only change what the window shows, so you can follow what an
        agent does. The work itself never needs them.
      </p>
      <p>
        The{" "}
        <a href={repo + "/blob/main/docs/mcp.md"}>MCP server documentation</a>{" "}
        describes their arguments and results.
      </p>
    </FilterList>
  );
}
