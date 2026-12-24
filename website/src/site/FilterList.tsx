import { useState, type ReactNode } from "react";
import { Search } from "lucide-react";
/** Names with what each does, under the title of their group. */
export type Groups = Record<string, Record<string, string>>;
const plain = (text: string) => text.toLowerCase().replace(/[\s_]/g, "");
type FilterListProps = {
  groups: Groups;
  placeholder: string;
  empty: string;
  row: (name: string, does: string) => ReactNode;
  children: ReactNode;
};
/** The groups with a box that filters them, and `children` between the two. */
export function FilterList({
  groups,
  placeholder,
  empty,
  row,
  children,
}: FilterListProps) {
  const [query, filter] = useState("");
  const matches = Object.entries(groups)
    .map(([group, items]) => ({
      group,
      rows: Object.entries(items).filter(([name, does]) =>
        plain(group + name + does).includes(plain(query)),
      ),
    }))
    .filter((item) => item.rows.length);
  return (
    <>
      <label className="filter">
        <Search />
        <input
          placeholder={placeholder}
          value={query}
          onChange={(e) => filter(e.target.value)}
        />
      </label>
      {children}
      {!matches.length && <p>{empty}</p>}
      {matches.map(({ group, rows }) => (
        <section key={group}>
          <h2>{group}</h2>
          {rows.map(([name, does]) => row(name, does))}
        </section>
      ))}
    </>
  );
}
