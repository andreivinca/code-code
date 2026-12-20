import { Folder } from "lucide-react";
import dotnet from "../../../crates/plugins/dotnet/src/icon.svg";
import go from "../../../crates/plugins/go/src/icon.svg";
import rust from "../../../crates/plugins/rust/src/icon.svg";
import sql from "../../../crates/plugins/sql/src/icon.svg";
import { catalog } from "../data";
const icons = { dotnet, go, rust, sql };
export function ProjectIcon({ name }: { name: string }) {
  const { kind } = catalog[name];
  return kind === "folder" ? (
    <Folder className="gold" />
  ) : (
    <i
      className={"logo " + kind}
      style={{ maskImage: 'url("' + icons[kind] + '")' }}
    />
  );
}
