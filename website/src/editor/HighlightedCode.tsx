const sqlTokens =
  /(--.*|'(?:''|[^'])*'|"(?:""|[^"])*"|\b(?:select|from|as|inner|join|on|group|order|by|asc|desc|having|where|in|is|null|not|or|and|limit|offset|distinct|left|right|outer|with|union|all|insert|into|values|update|set|delete|create|table|view)\b|\w+(?=\())/gi;
function tokenClass(token: string, next: string, sql: boolean) {
  if (token.startsWith("//") || token.startsWith("--")) return "comment";
  if (token.startsWith('"') || token.startsWith("'")) return "string";
  if (sql) return next.startsWith("(") ? "method" : "keyword";
  return /^[a-z]+$/.test(token) && token !== "main" ? "keyword" : "method";
}

function highlight(line: string, sql: boolean) {
  return line
    .split(
      sql
        ? sqlTokens
        : /(\/\/.*|".*?"|\b(?:fn|func|new|let|mut|pub|struct|use|impl|const|function|return|var|package|import|using)\b|\w+!?(?=\())/g,
    )
    .map((s, i, parts) =>
      i % 2 ? (
        <span key={i} className={tokenClass(s, parts[i + 1], sql)}>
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
  sql,
  debugLine,
}: {
  value: string;
  line: number;
  sql: boolean;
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
          {highlight(s, sql)}
        </div>
      ))}
    </>
  );
}
