import { useRef, useState } from "react";
import { Copy, Check, ArrowRight, ArrowUpRight, Download } from "lucide-react";
import { fixes, guides, topics, repo, type Topic } from "./guides";
import { Artwork } from "./Artwork";
import { Preview } from "./Preview";
import { Shortcuts } from "./Shortcuts";
import { McpTools } from "./McpTools";
import { DownloadPage } from "./Download";
function Command({ text }: { text: string }) {
  const target = useRef<HTMLElement>(null);
  const [state, set] = useState("Copy");
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      set("Copied");
    } catch {
      const range = document.createRange();
      const code = target.current!;
      range.selectNodeContents(code);
      window.getSelection()?.removeAllRanges();
      window.getSelection()?.addRange(range);
      set("Press Ctrl+C");
    }
    setTimeout(() => set("Copy"), 2000);
  }
  return (
    <div className="command">
      <code ref={target}>{text}</code>
      <button onClick={copy}>
        {state === "Copied" ? <Check /> : <Copy />}
        {state}
      </button>
    </div>
  );
}
export function Features() {
  return (
    <section className="features">
      <div className="eyebrow">Explore the IDE</div>
      <h2>Features & guides</h2>
      <div>
        {guides.map(({ id, title, icon: Icon, summary }) => (
          <a href={"#" + id} key={id}>
            <Icon />
            <div>
              <strong>{title}</strong>
              <p>{summary}</p>
            </div>
            <ArrowUpRight />
          </a>
        ))}
      </div>
    </section>
  );
}
export function Home() {
  return (
    <>
      <header className="hero">
        <Artwork />

        <h1>
          Switch projects.
          <br />
          Keep your context.
        </h1>
        <p>
          An open-source IDE for .NET, Node.js, Go, Rust and SQL. Run a query
          while your API is paused at a breakpoint, then return to the same line
          with your terminal and agent chat open.
        </p>
        <div className="actions">
          <a href="#download" className="primary">
            <Download />
            Download code-code
          </a>
          <a href="#quickstart">
            Quick start <ArrowRight />
          </a>
        </div>
      </header>
      <Preview />
      <Features />
    </>
  );
}
function Instruction({ text }: { text: string }) {
  const parts = text.split(
    /(\b(?:(?:(?:Ctrl|Alt|Shift)\+)+(?:F\d+|Left|Right|Enter|Tab|[A-Z]|[.\[`])|F\d+\b))/g,
  );
  return (
    <p>{parts.map((word, i) => (i % 2 ? <kbd key={i}>{word}</kbd> : word))}</p>
  );
}
export function Docs({ topic }: { topic: Topic }) {
  const next = topics[topics.indexOf(topic) + 1];
  return (
    <div className="docs">
      <div className="eyebrow">
        <a href="#overview">code-code</a> /{" "}
        {guides.includes(topic) ? "Guides" : "Reference"}
      </div>
      <h1>{topic.title}</h1>
      <p className="summary">{topic.summary}</p>
      {topic.id === "download" && <DownloadPage />}
      {topic.id === "mcp-tools" && <McpTools />}
      {topic.id === "shortcuts" && <Shortcuts />}
      {topic.id === "help" && (
        <>
          {fixes.map(([title, text, path]) => (
            <details key={title}>
              <summary>{title}</summary>
              <Instruction text={text} />
              <a href={"#" + path}>Read more →</a>
            </details>
          ))}
          <h2>Still stuck?</h2>
          <p>
            Check <a href={repo + "/issues"}>GitHub issues</a> or report a
            problem with the app version, platform and steps to reproduce it.
            Remove credentials and private paths from logs before sharing.
          </p>
        </>
      )}
      {topic.steps?.map(([title, body, snippet], i) => (
        <section className="step" key={title}>
          <h2>
            <small>{String(i + 1).padStart(2, "0")}</small>
            {title}
          </h2>
          <Instruction text={body} />
          {snippet && <Command text={snippet} />}
        </section>
      ))}
      {topic.demo && <Preview preset={topic.demo} />}
      {next && (
        <a href={"#" + next.id} className="next">
          Next <strong>{next.title}</strong>
          <ArrowRight />
        </a>
      )}
    </div>
  );
}
