import { useEffect, useRef, useState } from "react";
import { Search, X, CornerDownLeft } from "lucide-react";
import { topics, fixes } from "./guides";
import { keys } from "./Shortcuts";
import { tools } from "./tools";
export function SearchBox({ close }: { close: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [query, filter] = useState("");
  const [index, focus] = useState(0);
  const matches = topics
    .filter((t) => {
      const text = [
        t.title,
        t.summary,
        t.id === "help" ? fixes.flat().join(" ") : "",
        t.id === "download"
          ? "install linux windows macos android apk arm64 zip msi portable updates source"
          : "",
        t.steps?.flat().join(" "),
        t.id === "shortcuts" ? JSON.stringify(keys) : "",
        t.id === "mcp-tools" ? JSON.stringify(tools) : "",
      ]
        .join(" ")
        .toLowerCase();
      return query
        .toLowerCase()
        .trim()
        .split(/\s+/)
        .every((word) => text.includes(word));
    })
    .sort(
      (a, b) =>
        Number(b.title.toLowerCase().includes(query.toLowerCase())) -
        Number(a.title.toLowerCase().includes(query.toLowerCase())),
    );
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  useEffect(() => {
    ref.current?.querySelector(".chosen")?.scrollIntoView({ block: "nearest" });
  }, [index, query]);
  return (
    <dialog
      ref={ref}
      aria-label="Search documentation"
      onCancel={close}
      onClick={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div>
        <label className="filter">
          <Search />
          <input
            autoFocus
            placeholder="Search guides and shortcuts"
            value={query}
            onChange={(e) => {
              filter(e.target.value);
              focus(0);
            }}
            onKeyDown={(e) => {
              if (!matches.length) return;
              if (e.key === "Enter") {
                location.hash = matches[index].id;
                close();
              }
              if (["ArrowDown", "ArrowUp"].includes(e.key)) {
                e.preventDefault();
                focus(
                  (index + (e.key === "ArrowDown" ? 1 : -1) + matches.length) %
                    matches.length,
                );
              }
            }}
          />
          <button aria-label="Close search" onClick={close}>
            <X />
          </button>
        </label>
        <div className="results">
          {matches.map(({ id, title, icon: Icon }, i) => (
            <a
              key={id}
              href={"#" + id}
              className={index === i ? "chosen" : ""}
              onClick={close}
            >
              <Icon />
              {title}
              {index === i && <CornerDownLeft />}
            </a>
          ))}
          {!matches.length && <p>No results. Try “breakpoint” or “Ctrl+P”.</p>}
        </div>
      </div>
    </dialog>
  );
}
