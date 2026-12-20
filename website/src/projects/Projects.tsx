import { ChevronLeft, Plus, Search } from "lucide-react";
import { useState } from "react";
import { projectsOn, remoteMachines, type MachineName } from "../data";
import { Machine } from "./Machine";
import { ProjectRow } from "./ProjectRow";
import { useDemo } from "../state";
export function Projects() {
  const { popup, focused, backToLocal } = useDemo();
  const [filters, setFilters] = useState<Record<string, string>>({});
  const filter = filters[focused] ?? "";
  const query = filter.trim().toLowerCase();
  const local = focused === "local";
  function rows(machine: MachineName) {
    return projectsOn(machine)
      .filter((name) => name.toLowerCase().includes(query))
      .map((name) => <ProjectRow key={name} name={name} />);
  }
  const projects = rows(focused);
  const machines = local
    ? remoteMachines.map((name) => {
        const children = rows(name);
        if (!children.length) return null;
        return (
          <Machine key={name} name={name} searching={!!query}>
            {children}
          </Machine>
        );
      })
    : [];
  return (
    <>
      <div className="head projectsHead">
        {!local && (
          <button title="Back" onClick={backToLocal}>
            <ChevronLeft />
          </button>
        )}
        <span className="spacer">{local ? "Projects" : focused}</span>
        <button
          title="Choose project"
          onClick={() => popup({ projects: focused })}
        >
          <Plus />
        </button>
      </div>
      <label className="head filter">
        <Search />
        <input
          placeholder="Search projects"
          value={filter}
          onChange={(e) =>
            setFilters({ ...filters, [focused]: e.target.value })
          }
        />
      </label>
      <div className="scroll projectList" key={focused}>
        {projects}
        {machines}
        {!projects.length && !machines.some(Boolean) && (
          <p>No projects match</p>
        )}
      </div>
    </>
  );
}
