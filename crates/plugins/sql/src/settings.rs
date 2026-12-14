//! Where a SQL server added to code-code is kept: a folder of its own under code-code's
//! configuration folder, holding its settings (`sql-server.json`) and, apart, its password
//! (`password`, readable only by the user, as PostgreSQL's `.pgpass` is). The folder is the
//! server's project; the user never sees it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use code_code_core::paths;
use code_code_core::plugin::view::FormValues;
use crate::drivers::{Auth, ConnectionString, Encryption, Engine, ServerConfig};
use serde::{Deserialize, Serialize};

/// The file that makes a folder a SQL server's.
pub(crate) const SETTINGS_FILE: &str = "sql-server.json";
const PASSWORD_FILE: &str = "password";

/// A SQL server as code-code keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ServerSettings {
    /// What the Projects panel calls it.
    pub(crate) name: String,
    #[serde(flatten)]
    pub(crate) config: ServerConfig,
}

impl ServerSettings {
    /// The settings in the folder `dir`.
    pub(crate) fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(SETTINGS_FILE);
        let text = fs::read_to_string(&path).with_context(|| format!("Cannot read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} is not a SQL server's settings", path.display()))
    }

    /// The settings and password a creation form's values describe: what its connection
    /// string names, the other fields for the rest.
    pub(crate) fn from_form(values: &FormValues) -> Result<(Self, String)> {
        let text = |id: &str| values.get(id).map(|value| value.trim().to_string()).unwrap_or_default();
        let field = |id: &str| Some(text(id)).filter(|value| !value.is_empty());
        let parsed = match field("connection_string") {
            Some(connection_string) => ConnectionString::parse(&connection_string)?,
            None => ConnectionString::default(),
        };
        let engine = match text("engine").as_str() {
            "sql_server" => Engine::SqlServer,
            _ => Engine::Postgres,
        };
        let port = match (parsed.port, field("port")) {
            (Some(port), _) => port,
            (None, Some(port)) => port.parse().with_context(|| format!("{port} is not a port"))?,
            (None, None) => engine.default_port(),
        };
        let encryption = parsed.encryption.unwrap_or(match text("encryption").as_str() {
            "off" => Encryption::Off,
            "required" => Encryption::Required,
            _ => Encryption::Preferred,
        });
        let trust_certificate = parsed.trust_certificate.unwrap_or(text("trust_certificate") == "true");
        let host = parsed.host.or_else(|| field("host")).context("Host is required: give a connection string, or the host under Advanced")?;
        let user = parsed.user.or_else(|| field("user")).context("User is required: give a connection string, or the user under Advanced")?;
        let name = field("name").unwrap_or_else(|| format!("{host}:{port}"));
        let database = parsed.database.or_else(|| field("database"));
        let config = ServerConfig { engine, host, port, auth: Auth::Password { user }, database, encryption, trust_certificate };
        let password = parsed.password.or_else(|| values.get("password").cloned()).unwrap_or_default();
        Ok((Self { name, config }, password))
    }

    /// Keep the settings and `password` in a new folder; where it is.
    pub(crate) fn create(&self, password: &str) -> Result<PathBuf> {
        let root = paths::config_dir().context("code-code has no configuration folder here")?.join("sql-servers");
        let slug = slug(&self.name);
        let dir = (1..).map(|n| match n {
            1 => root.join(&slug),
            n => root.join(format!("{slug}-{n}")),
        });
        let dir = dir.into_iter().find(|dir| !dir.exists()).expect("some name is free");
        fs::create_dir_all(&dir).with_context(|| format!("Cannot create {}", dir.display()))?;
        fs::write(dir.join(SETTINGS_FILE), serde_json::to_string_pretty(self)?)?;
        write_private(&dir.join(PASSWORD_FILE), password)?;
        Ok(dir)
    }
}

/// The password kept in the folder `dir`; empty when none was.
pub(crate) fn password(dir: &Path) -> String {
    fs::read_to_string(dir.join(PASSWORD_FILE)).unwrap_or_default()
}

/// A file only the user may read.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).with_context(|| format!("Cannot write {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

/// A name as a folder's: letters, digits and dashes.
fn slug(name: &str) -> String {
    let slug: String = name.chars().map(slug_char).collect();
    let slug = slug.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    match slug.is_empty() {
        true => "server".to_string(),
        false => slug,
    }
}

/// `c` as it is kept in a folder's name.
fn slug_char(c: char) -> char {
    match c.is_ascii_alphanumeric() {
        true => c.to_ascii_lowercase(),
        false => '-',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_becomes_settings() {
        let values: FormValues = [("engine", "sql_server"), ("host", "sql01"), ("user", "sa"), ("password", "pw"), ("encryption", "required")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (settings, password) = ServerSettings::from_form(&values).unwrap();
        assert_eq!(settings.name, "sql01:1433");
        assert_eq!(settings.config.engine, Engine::SqlServer);
        assert_eq!(settings.config.encryption, Encryption::Required);
        assert_eq!(password, "pw");
    }

    #[test]
    fn the_connection_string_wins_over_the_fields() {
        let values: FormValues = [("engine", "postgres"), ("connection_string", "postgres://app:secret@db:6432/crm"), ("host", "other"), ("user", "sa"), ("password", "pw"), ("encryption", "off")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (settings, password) = ServerSettings::from_form(&values).unwrap();
        assert_eq!(settings.name, "db:6432");
        assert_eq!(settings.config.host, "db");
        assert_eq!(settings.config.user(), "app");
        assert_eq!(settings.config.database.as_deref(), Some("crm"));
        assert_eq!(settings.config.encryption, Encryption::Off);
        assert_eq!(password, "secret");
    }

    #[test]
    fn names_make_folder_names() {
        assert_eq!(slug("CRM (prod) #1"), "crm-prod-1");
        assert_eq!(slug("--"), "server");
    }
}
