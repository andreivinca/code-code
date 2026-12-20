import {
  Check,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  Copy,
  Loader,
} from "lucide-react";
import { catalog, initialProject, featuredThread } from "../data";
import { useState, useRef } from "react";
function Commands({ label, children }: { label: string; children: string }) {
  return (
    <details>
      <summary>
        <Check />
        {label}
        <ChevronRight />
      </summary>
      <pre>{children}</pre>
    </details>
  );
}
export function Ranking({ working }: { working: boolean }) {
  const [copied, setCopied] = useState(false);
  const response = useRef<HTMLDivElement>(null);
  return (
    <>
      <div className="previous">
        <CircleCheck />
        Done · GPT-6.3 Astra · 18s · 2.4k tokens{" "}
        <button
          title="Copy response"
          onClick={async () => {
            await navigator.clipboard.writeText(response.current!.innerText);
            setCopied(true);
          }}
        >
          {copied ? <Check /> : <Copy />}
        </button>
      </div>
      <div className="bubble">
        {catalog[initialProject].chats[featuredThread][0]}
      </div>
      <details className="steps">
        <summary>
          <i className="dot" />
          {working ? "Working for 24s" : "Stopped"}
          <ChevronDown />
          <small>4 steps · 4 cmds</small>
        </summary>
        Read catalog · Implement ranking · Test edge cases · Run CLI
      </details>
      <div ref={response}>
        <p>
          {catalog[initialProject].chats[featuredThread][1]} I’ll sort the
          values in ascending order so <code>Sirius</code> at −1.46 comes before
          Vega at 0.03.
        </p>
        <Commands label="Ran 2 commands">
          {"head data/stars.csv\ncat src/main.rs"}
        </Commands>
        <p>
          I added <code>brightest</code> in <u>src/lib.rs</u>. It caps the
          requested count at the number of stars available. A catalog with two
          entries now returns both, and an empty catalog returns an empty list.
        </p>
        <Commands label="Ran 2 checks">
          {"cargo fmt --check\ncargo test\n" +
            catalog[initialProject].commands["cargo test"]}
        </Commands>
        <p>
          Both tests passed. Here’s the top three from <u>data/stars.csv</u>:
        </p>
        <pre className="ranking">
          {catalog[initialProject].commands["cargo run"]}
        </pre>
        <p>
          Try <code>cargo run</code> in the terminal to see the same results.
        </p>
      </div>
      {working && (
        <div className="shell">
          <i className="dot" />
          <Loader /> Shell <span>/bin/bash</span> <b>-lc</b>{" "}
          <em>'cargo run --release'</em>
        </div>
      )}
    </>
  );
}
