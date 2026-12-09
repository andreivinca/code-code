//! Errors and warnings in what a build printed, as the TypeScript compiler
//! prints them: `src/a.ts(3,5): error TS2322: ...` or, with `--pretty`,
//! `src/a.ts:3:5 - error TS2322: ...`.

use std::path::Path;

use code_code_core::plugin::Diagnostic;

/// The error or warning on `line`; relative paths are in `dir`.
pub fn parse_diagnostic(line: &str, dir: &Path) -> Option<Diagnostic> {
    let line = line.trim();
    let (location, rest) = split_compact(line).or_else(|| split_pretty(line))?;
    let (file, line_number, column) = location;
    let (severity, rest) = rest.split_once(' ')?;
    let is_error = match severity {
        "error" => true,
        "warning" => false,
        _ => return None,
    };
    let (code, message) = rest.split_once(": ")?;
    if !code.starts_with("TS") {
        return None;
    }
    Some(Diagnostic { file: dir.join(file), line: line_number, column, is_error, code: code.to_string(), message: message.trim().to_string() })
}

type Location<'a> = (&'a str, usize, usize);

/// `file(line,column): rest`.
fn split_compact(line: &str) -> Option<(Location<'_>, &str)> {
    let (location, rest) = line.split_once("): ")?;
    let (file, position) = location.rsplit_once('(')?;
    let (row, column) = position.split_once(',')?;
    Some(((file, row.parse().ok()?, column.parse().ok()?), rest))
}

/// `file:line:column - rest`.
fn split_pretty(line: &str) -> Option<(Location<'_>, &str)> {
    let (location, rest) = line.split_once(" - ")?;
    let (location, column) = location.rsplit_once(':')?;
    let (file, row) = location.rsplit_once(':')?;
    Some(((file, row.parse().ok()?, column.parse().ok()?), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_formats() {
        let dir = Path::new("/repo/web");
        let compact = parse_diagnostic("src/main.ts(3,7): error TS2322: Type 'string' is not assignable to type 'number'.", dir).unwrap();
        assert_eq!(compact.file, dir.join("src/main.ts"));
        assert_eq!((compact.line, compact.column, compact.is_error), (3, 7, true));
        assert_eq!(compact.code, "TS2322");
        assert_eq!(compact.message, "Type 'string' is not assignable to type 'number'.");

        let pretty = parse_diagnostic("src/util.ts:12:1 - warning TS6133: 'x' is declared but its value is never read.", dir).unwrap();
        assert_eq!(pretty.file, dir.join("src/util.ts"));
        assert_eq!((pretty.line, pretty.column, pretty.is_error), (12, 1, false));
    }

    #[test]
    fn ignores_other_lines() {
        let dir = Path::new("/repo");
        assert!(parse_diagnostic("> web@1.0.0 build", dir).is_none());
        assert!(parse_diagnostic("vite v7.0.0 building for production...", dir).is_none());
        assert!(parse_diagnostic("Found 2 errors in 1 file.", dir).is_none());
    }
}
