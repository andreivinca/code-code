function highlight(line: string) {
  return line
    .split(
      /(\/\/.*|".*?"|\b(?:fn|func|new|let|mut|pub|struct|use|impl|const|function|return|var|package|import|using)\b|\w+!?(?=\())/g,
    )
    .map((s, i) =>
      i % 2 ? (
        <span
          key={i}
          className={
            s.startsWith("//")
              ? "comment"
              : s.startsWith('"')
                ? "string"
                : /^[a-z]+$/.test(s) && s !== "main"
                  ? "keyword"
                  : "method"
          }
        >
          {s}
        </span>
      ) : (
        s
      ),
    );
}
export function HighlightedCode({
  value,
  line,
  debugLine,
}: {
  value: string;
  line: number;
  debugLine: number;
}) {
  return (
    <>
      {value.split("\n").map((s, i) => (
        <div
          className={
            debugLine === i + 1 ? "statement" : line === i + 1 ? "here" : ""
          }
          key={i}
        >
          <b className={debugLine !== 0 && i === 11 ? "breakpoint" : ""}>
            {i + 1}
          </b>
          {highlight(s)}
        </div>
      ))}
    </>
  );
}
