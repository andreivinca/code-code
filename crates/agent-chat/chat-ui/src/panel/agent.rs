// Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf: crates/loft-ui/src/panel/agent.rs, only `clean_report` and its test.
//! A subagent's report, as the chat shows it.

/// Strip Claude Code's subagent hand-back wrapper: the framing preamble,
/// `<tools-used-before-summary>`/`<usage>` tags, the `agentId:` footer and
/// the two-space indentation the harness adds to every report line.
pub fn clean_report(raw: &str) -> String {
    fn strip_tag(text: &str, tag: &str) -> String {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let mut out = text.to_owned();
        while let Some(start) = out.find(&open) {
            let Some(end) = out[start..].find(&close) else {
                break;
            };
            out.replace_range(start..start + end + close.len(), "");
        }
        out
    }
    // A background launch only returns a receipt; the report comes later.
    if raw.trim_start().starts_with("Async agent launched") {
        return String::new();
    }
    let mut text = strip_tag(&strip_tag(raw, "tools-used-before-summary"), "usage");
    const MARKER: &str = "The report follows:";
    if text.contains("[Subagent hand-back]")
        && let Some(ix) = text.find(MARKER)
    {
        text = text[ix + MARKER.len()..].to_owned();
    }
    let lines: Vec<&str> = text
        .lines()
        .take_while(|l| !l.starts_with("agentId:"))
        .map(|l| l.strip_prefix("  ").unwrap_or(l))
        .collect();
    lines.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::clean_report;

    #[test]
    fn strips_subagent_wrapper() {
        let raw = "  <tools-used-before-summary>Bash</tools-used-before-summary>\n  \n[Subagent hand-back] blah. The report follows:\n  I ran `ls`.\n  \n  **7 entries**\nagentId: a1 (use SendMessage)\n<usage>subagent_tokens: 1\nduration_ms: 2</usage>";
        assert_eq!(clean_report(raw), "I ran `ls`.\n\n**7 entries**");
        assert_eq!(clean_report("plain report"), "plain report");
    }
}
