//! The shell another machine runs the commands of an SSH session with, and the
//! commands that find its code-code in that shell's words: where the code-code
//! running there takes connections ([`Endpoint`](crate::endpoint::Endpoint)), and
//! how to run code-code there when none runs.

/// The shell the other machine runs commands with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// PowerShell.
    Pwsh,
    Cmd,
    Posix,
}

/// Answers differently in each shell: cmd expands `%COMSPEC%` (its own path),
/// PowerShell `$PSHOME`, and a POSIX shell neither.
pub const PROBE: &str = "echo %COMSPEC% $PSHOME";

impl Shell {
    /// The shell that answered [`PROBE`] with `answer`.
    pub fn of(answer: &str) -> Self {
        if answer.to_lowercase().contains("cmd.exe") {
            return Shell::Cmd;
        }
        match answer.split_whitespace().count() {
            0 | 1 => Shell::Posix,
            _ => Shell::Pwsh,
        }
    }

    /// The command that prints the endpoint file, where [`Endpoint`](crate::endpoint::Endpoint) puts it there.
    /// An SSH session may lack the `XDG_RUNTIME_DIR` the code-code running there has
    /// (Tailscale SSH's do), so its usual place is read then.
    pub fn read_endpoint(self) -> &'static str {
        match self {
            Shell::Pwsh => "Get-Content -Raw -LiteralPath (Join-Path $env:LOCALAPPDATA 'code-code\\remote.json')",
            Shell::Cmd => "type \"%LOCALAPPDATA%\\code-code\\remote.json\"",
            Shell::Posix => {
                "cat \"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/code-code/remote.json\" 2>/dev/null || cat \"${XDG_DATA_HOME:-$HOME/.local/share}/code-code/remote.json\" 2>/dev/null || cat \"$HOME/Library/Application Support/code-code/remote.json\""
            }
        }
    }

    /// `program` as this shell runs it, quoted when it has spaces.
    pub fn command(self, program: &str) -> String {
        if !program.contains(char::is_whitespace) {
            return program.to_string();
        }
        match self {
            Shell::Pwsh => format!("& '{}'", program.replace('\'', "''")),
            Shell::Cmd => format!("\"{program}\""),
            Shell::Posix => format!("'{}'", program.replace('\'', "'\\''")),
        }
    }
}

/// Whether what the other machine's shell said means it found no such program:
/// PowerShell's, cmd's and POSIX shells' ways of saying so.
pub fn says_program_missing(said: &str) -> bool {
    const MISSING: [&str; 4] = ["CommandNotFoundException", "is not recognized as", "command not found", "No such file or directory"];
    MISSING.iter().any(|missing| said.contains(missing))
}

#[cfg(test)]
mod tests {
    use super::{Shell, says_program_missing};

    #[test]
    fn each_shell_answers_the_probe_its_own_way() {
        assert_eq!(Shell::of("C:\\WINDOWS\\system32\\cmd.exe $PSHOME\r\n"), Shell::Cmd);
        assert_eq!(Shell::of("%COMSPEC%\r\nC:\\Program Files\\PowerShell\\7\r\n"), Shell::Pwsh);
        assert_eq!(Shell::of("%COMSPEC%\r\nC:\\Windows\\System32\\WindowsPowerShell\\v1.0\r\n"), Shell::Pwsh);
        assert_eq!(Shell::of("%COMSPEC%\n"), Shell::Posix);
    }

    #[test]
    fn programs_with_spaces_are_quoted_for_their_shell() {
        assert_eq!(Shell::Pwsh.command("code-code"), "code-code");
        assert_eq!(Shell::Pwsh.command("C:\\Program Files\\code-code\\code-code.exe"), "& 'C:\\Program Files\\code-code\\code-code.exe'");
        assert_eq!(Shell::Cmd.command("C:\\My Tools\\code-code.exe"), "\"C:\\My Tools\\code-code.exe\"");
        assert_eq!(Shell::Posix.command("/opt/my tools/code-code"), "'/opt/my tools/code-code'");
    }

    #[test]
    fn shells_saying_code_code_is_missing_are_understood() {
        let powershell = "code-code : The term 'code-code' is not recognized as the name of a cmdlet, function, script file, or operable program.\n    + CategoryInfo          : ObjectNotFound: (code-code:String) [], CommandNotFoundException\n    + FullyQualifiedErrorId : CommandNotFoundException";
        assert!(says_program_missing(powershell));
        assert!(says_program_missing("'code-code' is not recognized as an internal or external command,"));
        assert!(says_program_missing("bash: line 1: code-code: command not found"));
        assert!(!says_program_missing("me@machine: Permission denied (password)."));
    }
}
