//! The errors and warnings MSBuild prints while building.

use std::path::PathBuf;

/// Parse `path(line,col): error CODE: message [project]` from MSBuild output.
pub fn parse_diagnostic(text: &str) -> Option<Diagnostic> {
    let (location, rest) = text.trim().split_once("): ")?;
    let (file, pos) = location.rsplit_once('(')?;
    let mut nums = pos.split(',').map(|n| n.trim().parse::<usize>().ok());
    let line = nums.next()??;
    let column = nums.next().flatten().unwrap_or(1);
    let (severity, rest) = rest.split_once(' ')?;
    if severity != "error" && severity != "warning" {
        return None;
    }
    let (code, message) = rest.split_once(": ").unwrap_or(("", rest));
    let message = message.rsplit_once(" [").map(|(m, _)| m).unwrap_or(message);
    Some(Diagnostic {
        file: PathBuf::from(file.trim()),
        line,
        column,
        is_error: severity == "error",
        code: code.to_string(),
        message: message.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub code: String,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_msbuild_diagnostics() {
        let d = parse_diagnostic(r"E:\src\Api\Program.cs(12,5): error CS1002: ; expected [E:\src\Api\Api.csproj]").unwrap();
        assert_eq!(d.line, 12);
        assert_eq!(d.column, 5);
        assert!(d.is_error);
        assert_eq!(d.code, "CS1002");
        assert_eq!(d.message, "; expected");
        assert!(parse_diagnostic("Build succeeded.").is_none());
    }
}
