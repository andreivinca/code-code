//! GitHub Copilot CLI, an agent of the chat's own (Agentloft has none):
//! `copilot --acp --stdio` is an ACP server, driven like OpenCode or Kiro.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The harness id the host registers Copilot under.
pub const ID: &str = "copilot";

/// The CLI's name on the login shell's PATH.
pub const BINARY: &str = "copilot";

/// The arguments that start its ACP server on stdin and stdout.
pub const ACP_ARGS: &[&str] = &["--acp", "--stdio"];

/// What the user runs to sign in.
pub const LOGIN_COMMAND: &str = "copilot login";

/// The tokens the CLI reads before its own sign-in, in its order.
const TOKEN_VARS: &[&str] = &["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"];

/// Whether Copilot can work: a token in the environment, or a user the CLI
/// remembers in `config.json` (`loggedInUsers`). The token itself may sit
/// in the system keychain, which isn't read here.
pub fn auth(env: &HashMap<String, String>, home: Option<&Path>) -> loft_protocol::HarnessAuth {
    let account = token_var(env)
        .map(str::to_owned)
        .or_else(|| logged_in_user(&config_dir(env, home)?));
    let signed_in = account.is_some();
    loft_protocol::HarnessAuth {
        signed_in,
        account,
        login_command: Some(LOGIN_COMMAND.into()),
        hint: (!signed_in).then(|| format!("Run `{LOGIN_COMMAND}` to sign in.")),
    }
}

fn token_var(env: &HashMap<String, String>) -> Option<&'static str> {
    TOKEN_VARS
        .iter()
        .copied()
        .find(|key| env.get(*key).is_some_and(|v| !v.trim().is_empty()))
}

/// `$COPILOT_HOME`, else `~/.copilot`.
fn config_dir(env: &HashMap<String, String>, home: Option<&Path>) -> Option<PathBuf> {
    env.get("COPILOT_HOME")
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".copilot")))
}

/// The login of the first user in `config.json`'s `loggedInUsers`.
fn logged_in_user(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("config.json")).ok()?;
    let config: serde_json::Value = serde_json::from_str(&text).ok()?;
    let user = config.get("loggedInUsers")?.as_array()?.first()?;
    let login = user.get("login")?.as_str()?;
    Some(login.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_signs_in() {
        let env = HashMap::from([("GH_TOKEN".to_owned(), "ghp_x".to_owned())]);
        let auth = auth(&env, None);
        assert!(auth.signed_in);
        assert_eq!(auth.account.as_deref(), Some("GH_TOKEN"));
    }

    #[test]
    fn a_remembered_user_signs_in() {
        let dir = std::env::temp_dir().join(format!("copilot-auth-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            r#"{"loggedInUsers":[{"host":"https://github.com","login":"octocat"}]}"#,
        )
        .unwrap();
        let env = HashMap::from([("COPILOT_HOME".to_owned(), dir.display().to_string())]);
        let auth = auth(&env, None);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(auth.signed_in);
        assert_eq!(auth.account.as_deref(), Some("octocat"));
    }

    #[test]
    fn nothing_asks_to_sign_in() {
        let auth = auth(&HashMap::new(), None);
        assert!(!auth.signed_in);
        assert_eq!(auth.hint.as_deref(), Some("Run `copilot login` to sign in."));
    }
}
