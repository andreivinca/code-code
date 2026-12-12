//! Reading the errors and warnings a build printed: the parts compilers print the
//! same way, which the plugins' own parsers share.

/// Where a compiler says an error is, as it printed it.
pub struct Location<'a> {
    pub file: &'a str,
    pub line: usize,
    pub column: usize,
}

/// Whether `severity`, a word a compiler printed, is `error` and not `warning`;
/// `None` for any other word.
pub fn is_error(severity: &str) -> Option<bool> {
    match severity {
        "error" => Some(true),
        "warning" => Some(false),
        _ => None,
    }
}

/// The place `text` names as `file:line:column`.
pub fn colon_location(text: &str) -> Option<Location<'_>> {
    let (text, column) = text.rsplit_once(':')?;
    let (file, line) = text.rsplit_once(':')?;
    Some(Location { file, line: line.parse().ok()?, column: column.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_places_and_severities() {
        let place = colon_location(r"C:\src\main.rs:5:9").unwrap();
        assert_eq!((place.file, place.line, place.column), (r"C:\src\main.rs", 5, 9));
        assert!(colon_location("src/main.rs:5").is_none());
        assert!(colon_location("src/main.rs:x:9").is_none());
        assert_eq!(is_error("error"), Some(true));
        assert_eq!(is_error("warning"), Some(false));
        assert_eq!(is_error("note"), None);
    }
}
