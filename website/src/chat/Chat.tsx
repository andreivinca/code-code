import { useEffect, useRef, useState, type ReactNode } from "react";
import { catalog, featuredThread, homeDirectory } from "../data";
import { Composer } from "./Composer";
import { Ranking } from "./Ranking";
type Conversation = {
  messages: { prompt: string; answer: string }[];
  working: boolean;
  draft?: string;
};
export function Chat({
  lead = false,
  thread,
  header,
  file,
  project,
}: {
  lead?: boolean;
  thread: string;
  header: ReactNode;
  file: string;
  project: string;
}) {
  const id = project + ":" + thread;
  const [conversations, setConversations] = useState<
    Record<string, Conversation>
  >({});
  function save(value: Conversation) {
    setConversations((all) => ({ ...all, [id]: value }));
  }
  const example = lead ? undefined : catalog[project].chats[thread];
  const release = thread === featuredThread;
  const {
    working,
    messages,
    draft = "",
  } = conversations[id] ?? {
    working: release,
    messages: [],
  };
  const history = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (messages.length)
      history.current!.scrollTop = history.current!.scrollHeight;
  }, [messages]);
  return (
    <>
      {header}
      <div
        key={id}
        className={"history " + (lead ? "narrow" : "")}
        ref={history}
      >
        {release ? (
          <Ranking working={working} />
        ) : example ? (
          <>
            <div className="bubble">{example[0]}</div>
            <p>{example[1]}</p>
          </>
        ) : (
          !messages.length && (
            <div className="empty">
              What should we
              <br /> work on?
              <small>{lead ? "Claude works in" : "Working in"}</small>
              <u>{lead ? homeDirectory(project) : project}</u>
            </div>
          )
        )}
        {messages.map((m, i) => (
          <div key={i}>
            <div className="bubble">{m.prompt}</div>
            <p>{m.answer}</p>
          </div>
        ))}
      </div>
      <Composer
        key={"composer:" + id}
        working={working}
        lead={lead}
        file={file}
        text={draft}
        setText={(text) => save({ working, messages, draft: text })}
        onStop={() => save({ working: false, messages, draft })}
        onSend={(prompt, answer) =>
          save({ working: false, messages: [...messages, { prompt, answer }] })
        }
      />
    </>
  );
}
