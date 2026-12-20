import { useEffect, useRef, type ReactNode } from "react";
import { catalog, featuredThread } from "../data";
import { Composer } from "./Composer";
import { Ranking } from "./Ranking";
export type Conversation = {
  messages: { prompt: string; answer: string }[];
  working: boolean;
};
export function Chat({
  conversation,
  save,
  lead = false,
  thread,
  header,
  file,
  project,
}: {
  conversation?: Conversation;
  save: (c: Conversation) => void;
  lead?: boolean;
  thread: string;
  header: ReactNode;
  file: string;
  project: string;
}) {
  const example = lead ? undefined : catalog[project].chats[thread];
  const release = thread === featuredThread;
  const { working, messages } = conversation ?? {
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
      <div className={"history " + (lead ? "narrow" : "")} ref={history}>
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
              <u>{lead ? "/home/demo" : project}</u>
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
        working={working}
        lead={lead}
        file={file}
        onStop={() => save({ working: false, messages })}
        onSend={(prompt, answer) =>
          save({ working: false, messages: [...messages, { prompt, answer }] })
        }
      />
    </>
  );
}
