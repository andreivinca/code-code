import { useEffect, useState } from "react";
import {
  Sun,
  Moon,
  Monitor,
  Search,
  Menu,
  X,
  ArrowUpRight,
} from "lucide-react";
import logo from "../../../assets/code-code.svg?no-inline";
import { intro, guides, reference, repo } from "./guides";

type SidebarProps = {
  current: string;
  menu: boolean;
  toggle: (open: boolean) => void;
  onSearch: () => void;
};

export function Sidebar({ current, menu, toggle, onSearch }: SidebarProps) {
  const [theme, setTheme] = useState(
    localStorage.getItem("appearance") || "dark",
  );
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("appearance", theme);
  }, [theme]);
  const themes = ["dark", "light", "system"];
  const next = (themes.indexOf(theme) + 1) % themes.length;
  const ThemeIcon = [Moon, Sun, Monitor][next];

  function closeMenu() {
    toggle(false);
    window.scrollTo(0, 0);
  }
  return (
    <aside>
      <button
        className="menu"
        aria-label="Navigation"
        aria-expanded={menu}
        aria-controls="site-menu"
        onClick={() => toggle(!menu)}
      >
        {menu ? <X /> : <Menu />}
      </button>
      <div className="brand">
        <a href="#overview" onClick={closeMenu}>
          <img src={logo} alt="" width="40" height="40" />
          code-code
        </a>
      </div>

      <button className="search" aria-label="Search site" onClick={onSearch}>
        <Search />
        <span>Search docs</span>
        <kbd>/</kbd>
      </button>
      <div id="site-menu" className={menu ? "menuPanel open" : "menuPanel"}>
        <nav aria-label="Main">
          {Object.entries({
            Product: intro,
            Guides: guides,
            Reference: reference,
          }).map(([label, list]) => (
            <div key={label}>
              <h3>{label}</h3>
              {list.map(({ id, title, icon: Icon }) => (
                <a
                  href={"#" + id}
                  key={id}
                  onClick={closeMenu}
                  aria-current={current === id ? "page" : undefined}
                >
                  <Icon />
                  <span>{title}</span>
                </a>
              ))}
            </div>
          ))}
        </nav>
        <div className="utilities">
          <a href={repo}>
            GitHub <ArrowUpRight />
          </a>
          <button
            title={themes[next] + " theme"}
            onClick={() => setTheme(themes[next])}
          >
            <ThemeIcon />
          </button>
        </div>
      </div>
    </aside>
  );
}
