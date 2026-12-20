import { createRoot } from "react-dom/client";
import { useEffect, useState, useLayoutEffect } from "react";
import { ArrowUpRight } from "lucide-react";
import { Sidebar } from "./Sidebar";
import "@fontsource/inter/latin-400.css";
import "@fontsource/jetbrains-mono/latin-400.css";
import "@fontsource/inter/latin-600.css";
import { topics, intro, repo } from "./guides";
import { Docs, Home } from "./Docs";
import { SearchBox } from "./Search";
import "./site.css";
function Site() {
  const [page, go] = useState(location.hash.slice(1));
  const topic = topics.find((t) => t.id === page) ?? intro[0];
  const [menu, toggle] = useState(false);
  const [search, show] = useState(false);
  useEffect(() => {
    const mobile = matchMedia("(max-width: 880px)");
    const closeMenu = () => toggle(false);
    mobile.addEventListener("change", closeMenu);
    return () => mobile.removeEventListener("change", closeMenu);
  }, []);
  useLayoutEffect(() => {
    const change = () => {
      go(location.hash.slice(1));
      toggle(false);
      show(false);
      window.scrollTo(0, 0);
    };
    const key = (e: KeyboardEvent) => {
      if (
        (e.key === "/" && !search && !(e.target instanceof HTMLInputElement)) ||
        ((e.ctrlKey || e.metaKey) && e.key === "k")
      ) {
        e.preventDefault();
        toggle(false);
        show(true);
      }
      if (e.key === "Escape") {
        show(false);
        toggle(false);
      }
    };
    window.addEventListener("hashchange", change);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("hashchange", change);
      window.removeEventListener("keydown", key);
    };
  }, [search]);
  useEffect(() => {
    document.title =
      topic.id === "overview"
        ? "code-code — A multi-project IDE with coding agents"
        : topic.title + " · code-code";
  }, [topic]);
  return (
    <div className="shell">
      <Sidebar
        current={topic.id}
        menu={menu}
        toggle={toggle}
        onSearch={() => {
          toggle(false);
          show(true);
        }}
      />
      {menu && <div className="menuBackdrop" onClick={() => toggle(false)} />}
      <main inert={menu}>
        {topic.id === "overview" ? (
          <Home />
        ) : (
          <Docs topic={topic} key={topic.id} />
        )}
        <footer>
          <span>code-code · Apache 2.0</span>
          <a href={repo}>
            GitHub
            <ArrowUpRight />
          </a>
          <a href={repo + "/releases"}>
            Releases <ArrowUpRight />
          </a>
          <a href={repo + "/issues"}>
            Issues <ArrowUpRight />
          </a>
        </footer>
      </main>
      {search && <SearchBox close={() => show(false)} />}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<Site />);
