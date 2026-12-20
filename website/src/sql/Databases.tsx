import { useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  Columns3,
  Database,
  Eye,
  Folder,
  Plus,
  RefreshCw,
  Search,
  Table2,
} from "lucide-react";
import { useDemo } from "../state";
import type { Relation } from "./types";

function TableRow({
  relation,
  filter,
}: {
  relation: Relation;
  filter: string;
}) {
  const { database, selectRows } = useDemo();
  const [expanded, setExpanded] = useState(false);
  const { name, view, columns } = relation;
  const matches = columns.filter((column) =>
    column.name.toLowerCase().includes(filter),
  );
  const nameMatches = ("public." + name).toLowerCase().includes(filter);
  if (!nameMatches && !matches.length) return null;
  const open = expanded || !nameMatches;
  const Icon = view ? Eye : Table2;
  return (
    <>
      <div className="relation">
        <button
          title={"Columns of " + name}
          aria-expanded={open}
          onClick={() => setExpanded(!expanded)}
        >
          {open ? <ChevronDown /> : <ChevronRight />}
        </button>
        <button
          title={"Select Top 1000 Rows from public." + name}
          disabled={database.pending !== null}
          onClick={() => selectRows(name)}
        >
          <Icon />
          <span>public.{name}</span>
        </button>
      </div>
      {open &&
        (nameMatches ? columns : matches).map((column) => (
          <div
            className="dbColumn"
            key={column.name}
            title={column.name + " · " + column.type}
          >
            <Columns3 /> {column.name} <small>{column.type}</small>
          </div>
        ))}
    </>
  );
}

export function Databases() {
  const { newQuery, database } = useDemo();
  const [search, setSearch] = useState("");
  const [collapsed, setCollapsed] = useState<string[]>([]);
  const filter = search.trim().toLowerCase();
  function toggle(name: string) {
    setCollapsed((items) =>
      items.includes(name) ? items.filter((n) => n !== name) : [...items, name],
    );
  }
  const open = (name: string) => !!filter || !collapsed.includes(name);
  return (
    <>
      <div className="head dbHead">
        Databases
        <span className="spacer" />
        <button title="New Query" onClick={newQuery}>
          <Plus />
        </button>
        <button
          title="Refresh databases"
          disabled={database.pending !== null}
          onClick={database.refresh}
        >
          <RefreshCw />
        </button>
      </div>
      <label className="head filter">
        <Search />
        <input
          placeholder="Search databases"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </label>
      <div className="scroll dbTree">
        <button
          className="row"
          aria-expanded={open("postgres")}
          onClick={() => toggle("postgres")}
        >
          {open("postgres") ? <ChevronDown /> : <ChevronRight />}
          <Database /> postgres
        </button>
        {database.schemaError && <p role="alert">{database.schemaError}</p>}
        {!database.schema.length && database.pending !== null && (
          <p>Connecting…</p>
        )}
        {open("postgres") &&
          ["Tables", "Views"].map((group) => (
            <div className="dbGroup" key={group}>
              <button
                className="row"
                aria-expanded={open(group)}
                onClick={() => toggle(group)}
              >
                {open(group) ? <ChevronDown /> : <ChevronRight />}
                <Folder className="gold" /> {group}
              </button>
              {open(group) &&
                database.schema
                  .filter((r) => r.view === (group === "Views"))
                  .map((r) => (
                    <TableRow relation={r} key={r.name} filter={filter} />
                  ))}
            </div>
          ))}
      </div>
    </>
  );
}
