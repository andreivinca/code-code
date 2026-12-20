import { Plus, Search } from "lucide-react";
import { useState } from "react";
import { catalog, remoteMachine } from "../data";
import { remoteProjects } from "../state";
import { Machine } from "./Machine";
import { ProjectRow } from "./ProjectRow";
import { useDemo } from "../state";
export function Projects() {
  const { popup } = useDemo();
  const [filter, search] = useState("");
  const row = (name: string) =>
    name.toLowerCase().includes(filter.toLowerCase()) ? (
      <ProjectRow key={name} name={name} />
    ) : null;
  return (
    <>
      <div className="head projectsHead">
        Projects
        <span className="spacer" />
        <button title="Choose project" onClick={() => popup("projects")}>
          <Plus />
        </button>
      </div>
      <label className="head filter">
        <Search />
        <input
          placeholder="Search projects"
          value={filter}
          onChange={(e) => search(e.target.value)}
        />
      </label>
      <div className="scroll projectList">
        {Object.keys(catalog)
          .filter((name) => !remoteProjects.includes(name))
          .map(row)}
        <Machine name={remoteMachine} filter={filter}>
          {remoteProjects.map(row)}
        </Machine>
      </div>
    </>
  );
}
