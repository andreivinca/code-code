//! Errors in what `go build` and `go vet` printed: `./cmd/api/main.go:12:5: undefined: x`,
//! the column left out at times. Go has no warnings; everything it prints there is an error.

use std::path::Path;

use code_code_core::plugin::Diagnostic;

/// The error on `line`; relative paths are in `dir`, where the command ran.
pub fn parse_diagnostic(line: &str, dir: &Path) -> Option<Diagnostic> {
    let line = line.trim();
    let line = line.strip_prefix("vet: ").unwrap_or(line);
    let end = line.find(".go:")? + ".go".len();
    let (file, rest) = line.split_at(end);
    let (number, rest) = rest[1..].split_once(':')?;
    let line_number = number.parse().ok()?;
    let column_and_message = rest.split_once(':').and_then(|(column, message)| Some((column.parse::<usize>().ok()?, message)));
    let (column, message) = column_and_message.unwrap_or((1, rest));
    let message = message.trim();
    if message.is_empty() {
        return None;
    }
    Some(Diagnostic { file: dir.join(file), line: line_number, column, is_error: true, code: String::new(), message: message.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_go_errors() {
        let dir = Path::new("/repo");
        let error = parse_diagnostic("./cmd/api/main.go:12:5: undefined: handler", dir).unwrap();
        assert_eq!(error.file, dir.join("./cmd/api/main.go"));
        assert_eq!((error.line, error.column, error.is_error), (12, 5, true));
        assert_eq!(error.message, "undefined: handler");

        let unused = parse_diagnostic("main.go:4:2: \"os\" imported and not used", dir).unwrap();
        assert_eq!((unused.line, unused.column), (4, 2));
        assert_eq!(unused.message, "\"os\" imported and not used");

        let vet = parse_diagnostic("vet: ./store.go:30: fmt.Printf format %d has arg s of wrong type string", dir).unwrap();
        assert_eq!((vet.line, vet.column), (30, 1));
        assert_eq!(vet.message, "fmt.Printf format %d has arg s of wrong type string");
    }

    #[test]
    fn ignores_other_lines() {
        let dir = Path::new("/repo");
        assert!(parse_diagnostic("# example.com/app/cmd/api", dir).is_none());
        assert!(parse_diagnostic("go: downloading github.com/x/y v1.2.3", dir).is_none());
    }
}
