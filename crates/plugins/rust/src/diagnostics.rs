//! Errors and warnings in what `cargo build --message-format=short` printed:
//! `src/main.rs:5:9: error[E0425]: cannot find value `y` in this scope`.

use std::path::Path;

use code_code_core::plugin::Diagnostic;

/// The error or warning on `line`; relative paths are in `root`, the workspace's folder.
pub fn parse_diagnostic(line: &str, root: &Path) -> Option<Diagnostic> {
    let line = line.trim();
    let (location, rest) = [": error", ": warning"].iter().filter_map(|marker| line.find(marker)).min().map(|at| line.split_at(at))?;
    let (location, column) = location.rsplit_once(':')?;
    let (file, line_number) = location.rsplit_once(':')?;
    let rest = &rest[2..];
    let (severity, message) = rest.split_once(": ")?;
    let (severity, code) = match severity.split_once('[') {
        Some((severity, code)) => (severity, code.trim_end_matches(']')),
        None => (severity, ""),
    };
    let is_error = match severity {
        "error" => true,
        "warning" => false,
        _ => return None,
    };
    Some(Diagnostic {
        file: root.join(file),
        line: line_number.parse().ok()?,
        column: column.parse().ok()?,
        is_error,
        code: code.to_string(),
        message: message.trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_errors_and_warnings() {
        let root = Path::new("/w");
        let error = parse_diagnostic("src/main.rs:5:9: error[E0425]: cannot find value `y` in this scope", root).unwrap();
        assert_eq!(error.file, root.join("src/main.rs"));
        assert_eq!((error.line, error.column, error.is_error), (5, 9, true));
        assert_eq!(error.code, "E0425");
        assert_eq!(error.message, "cannot find value `y` in this scope");

        let warning = parse_diagnostic("crates/util/src/lib.rs:2:9: warning: unused variable: `x`", root).unwrap();
        assert_eq!(warning.file, root.join("crates/util/src/lib.rs"));
        assert_eq!((warning.line, warning.column, warning.is_error), (2, 9, false));
        assert_eq!(warning.code, "");
        assert_eq!(warning.message, "unused variable: `x`");
    }

    #[test]
    fn ignores_lines_without_a_place() {
        let root = Path::new("/w");
        assert!(parse_diagnostic("error: could not compile `app` (bin \"app\") due to 1 previous error", root).is_none());
        assert!(parse_diagnostic("warning: `app` (bin \"app\") generated 1 warning", root).is_none());
        assert!(parse_diagnostic("   Compiling app v0.1.0 (/w)", root).is_none());
    }
}
