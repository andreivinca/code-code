import { useEffect, useRef, useState } from "react";
import { Search, Check } from "lucide-react";
import { catalog } from "../data";
import { ProjectIcon } from "../projects/ProjectIcon";
import { useDemo } from "../state";
import "./threadPalette.css";

export function ThreadPalette() {
  const { project, ws, projectThreads, choose, popup } = useDemo();
  const dialog = useRef<HTMLDialogElement>(null);
  const [query, search] = useState("");
  const [cursor, highlight] = useState(0);
  const rows = Object.keys(catalog)
    .flatMap((name) =>
      projectThreads(name).map((title) => ({
        name,
        title,
        current: name === project && title === ws.thread,
      })),
    )
    .sort((a, b) => Number(b.current) - Number(a.current))
    .filter(({ name, title }) =>
      (name + " " + title).toLowerCase().includes(query.trim().toLowerCase()),
    );

  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  useEffect(() => {
    dialog.current
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView({ block: "nearest" });
  }, [cursor, query]);
  return (
    <dialog
      ref={dialog}
      className="threadPalette"
      aria-label="All threads"
      onCancel={() => popup("")}
      onClick={(e) => {
        if (e.target === e.currentTarget) popup("");
      }}
    >
      <div>
        <label>
          <Search />
          <input
            autoFocus
            role="combobox"
            aria-label="Search threads"
            aria-expanded="true"
            aria-controls="threadList"
            aria-activedescendant={rows.length ? "thread-" + cursor : undefined}
            placeholder="Search threads across projects"
            value={query}
            onChange={(e) => {
              search(e.target.value);
              highlight(0);
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || !rows.length) return;
              if (e.key === "Enter") {
                const row = rows[cursor];
                choose(row.name, row.title);
              }
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                highlight(
                  (cursor + (e.key === "ArrowDown" ? 1 : -1) + rows.length) %
                    rows.length,
                );
              }
            }}
          />
        </label>
        <div role="listbox" id="threadList" aria-label="Threads">
          {rows.map(({ name, title, current }, index) => (
            <button
              role="option"
              aria-selected={cursor === index}
              key={name + ":" + title}
              id={"thread-" + index}
              tabIndex={-1}
              onMouseMove={() => highlight(index)}
              onClick={() => choose(name, title)}
            >
              <ProjectIcon name={name} />
              <span>{title}</span>
              {current && <Check />}
              <small>{name}</small>
            </button>
          ))}
          {!rows.length && <p>No matching threads</p>}
        </div>
      </div>
    </dialog>
  );
}
