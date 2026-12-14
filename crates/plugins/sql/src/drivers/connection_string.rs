//! Connection strings as people copy them from their applications: a PostgreSQL URL
//! (`postgres://user:password@host:5432/database?sslmode=require`), libpq's keywords
//! (`host=db user=app dbname=crm`), and the `Key=Value;` lists of ADO.NET, SqlClient and
//! Npgsql (`Server=tcp:db,1433;User Id=sa;Password=...;Encrypt=true`).

use anyhow::{Context, Result, bail};

use crate::drivers::config::{Encryption, Engine, ServerConfig};

/// What a connection string names; `None` for what it leaves out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionString {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub database: Option<String>,
    pub encryption: Option<Encryption>,
    pub trust_certificate: Option<bool>,
}

impl ConnectionString {
    /// Read `text`, whichever of the forms it is in.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        match url_body(text) {
            Some(body) => Self::from_url(body),
            None => {
                let pairs = match text.contains(';') {
                    true => semicolon_pairs(text),
                    false => keyword_pairs(text)?,
                };
                Self::from_pairs(pairs)
            }
        }
    }

    /// `config` as a `Key=Value;` connection string, without the password: SqlClient's
    /// keys for SQL Server, Npgsql's for PostgreSQL. [`Self::parse`] reads it back.
    pub fn write(config: &ServerConfig) -> String {
        let mut pairs: Vec<(&str, String)> = match config.engine {
            Engine::SqlServer => vec![("Server", format!("{},{}", config.host, config.port))],
            Engine::Postgres => vec![("Host", config.host.clone()), ("Port", config.port.to_string())],
        };
        if let Some(database) = &config.database {
            pairs.push(("Database", database.clone()));
        }
        pairs.push(("User Id", config.user().to_string()));
        let encryption = match (config.engine, config.encryption) {
            (Engine::Postgres, Encryption::Off) => Some(("SSL Mode", "Disable")),
            (Engine::Postgres, Encryption::Preferred) => Some(("SSL Mode", "Prefer")),
            (Engine::Postgres, Encryption::Required) => Some(("SSL Mode", "Require")),
            (Engine::SqlServer, Encryption::Off) => Some(("Encrypt", "false")),
            (Engine::SqlServer, Encryption::Required) => Some(("Encrypt", "true")),
            (Engine::SqlServer, Encryption::Preferred) => None,
        };
        pairs.extend(encryption.map(|(key, value)| (key, value.to_string())));
        if config.trust_certificate {
            pairs.push(("TrustServerCertificate", "true".to_string()));
        }
        pairs.iter().map(|(key, value)| format!("{key}={}", quoted(value))).collect::<Vec<_>>().join(";")
    }

    /// A URL after its scheme: `[user[:password]@]host[:port][/database][?parameters]`.
    fn from_url(body: &str) -> Result<Self> {
        let (body, query) = body.split_once('?').unwrap_or((body, ""));
        let (authority, database) = body.split_once('/').unwrap_or((body, ""));
        let (credentials, address) = match authority.rsplit_once('@') {
            Some((credentials, address)) => (Some(credentials), address),
            None => (None, authority),
        };
        let mut parsed = Self::default();
        if let Some(credentials) = credentials {
            let (user, password) = match credentials.split_once(':') {
                Some((user, password)) => (user, Some(password)),
                None => (credentials, None),
            };
            parsed.user = non_empty(percent_decode(user)?);
            parsed.password = password.map(percent_decode).transpose()?;
        }
        let (host, port) = split_address(address);
        parsed.host = non_empty(percent_decode(host)?);
        parsed.port = port.map(parse_port).transpose()?;
        parsed.database = non_empty(percent_decode(database)?);
        let parameters = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            Ok((percent_decode(key)?, percent_decode(value)?))
        });
        let parameters = parameters.collect::<Result<Vec<_>>>()?;
        parsed.apply(parameters)?;
        Ok(parsed)
    }

    /// The `(key, value)`s of the keyword forms.
    fn from_pairs(pairs: Vec<(String, String)>) -> Result<Self> {
        let mut parsed = Self::default();
        parsed.apply(pairs)?;
        Ok(parsed)
    }

    /// Take what `pairs` name, their keys in any case and spelling the drivers accept.
    fn apply(&mut self, pairs: Vec<(String, String)>) -> Result<()> {
        for (key, value) in pairs {
            let key: String = key.to_ascii_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
            match key.as_str() {
                "host" | "server" | "datasource" | "address" | "addr" | "networkaddress" | "hostaddr" => self.set_server(&value)?,
                "port" => self.port = Some(parse_port(&value)?),
                "user" | "userid" | "uid" | "username" => self.user = non_empty(value),
                "password" | "pwd" => self.password = Some(value),
                "database" | "dbname" | "initialcatalog" => self.database = non_empty(value),
                "sslmode" => self.encryption = Some(ssl_mode(&value)?),
                "encrypt" => self.encryption = Some(encrypt(&value)?),
                "trustservercertificate" => self.trust_certificate = Some(flag(&value)?),
                _ => {}
            }
        }
        Ok(())
    }

    /// SQL Server's `Server`: `[tcp:]host[,port]`; a named instance needs its port.
    fn set_server(&mut self, value: &str) -> Result<()> {
        let value = value.strip_prefix("tcp:").unwrap_or(value);
        let (host, port) = match value.split_once(',') {
            Some((host, port)) => (host.trim(), Some(parse_port(port.trim())?)),
            None => (value, None),
        };
        if let Some((_, instance)) = host.split_once('\\') {
            bail!("Named instances ({instance}) are not supported: give the instance's port, as Server=host,port");
        }
        self.host = non_empty(host.to_string());
        if port.is_some() {
            self.port = port;
        }
        Ok(())
    }
}

/// The URL's part after `postgres://` or `postgresql://`.
fn url_body(text: &str) -> Option<&str> {
    ["postgres://", "postgresql://"].iter().find_map(|scheme| text.get(..scheme.len()).filter(|start| start.eq_ignore_ascii_case(scheme)).map(|_| &text[scheme.len()..]))
}

/// A URL's `host[:port]`, its IPv6 host written in brackets (`[::1]:5432`).
fn split_address(address: &str) -> (&str, Option<&str>) {
    if let Some((host, rest)) = address.strip_prefix('[').and_then(|inner| inner.split_once(']')) {
        return (host, rest.strip_prefix(':'));
    }
    match address.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (address, None),
    }
}

/// `Key=Value;Key="Va;lue"`: the ADO.NET form.
fn semicolon_pairs(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut rest = text;
    while !rest.trim().is_empty() {
        let (key, after) = rest.split_once('=').unwrap_or((rest, ""));
        let after = after.trim_start();
        let (value, next) = match after.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let inner = &after[1..];
                let end = inner.find(quote).unwrap_or(inner.len());
                let next = inner.get(end + 1..).unwrap_or("");
                (inner[..end].to_string(), next.split_once(';').map_or("", |(_, next)| next))
            }
            _ => {
                let (value, next) = after.split_once(';').unwrap_or((after, ""));
                (value.trim().to_string(), next)
            }
        };
        pairs.push((key.trim().trim_start_matches(';').trim().to_string(), value));
        rest = next;
    }
    pairs
}

/// `key=value key='a value'`: libpq's form.
fn keyword_pairs(text: &str) -> Result<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        let key: String = std::iter::from_fn(|| chars.next_if(|c| *c != '=' && !c.is_whitespace())).collect();
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.next() != Some('=') {
            bail!("{key} has no value: write {key}=value");
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut value = String::new();
        match chars.next_if_eq(&'\'') {
            Some(_) => loop {
                match chars.next() {
                    Some('\\') => value.extend(chars.next()),
                    Some('\'') => break,
                    Some(c) => value.push(c),
                    None => bail!("The value of {key} has no closing quote"),
                }
            },
            None => value.extend(std::iter::from_fn(|| chars.next_if(|c| !c.is_whitespace()))),
        }
        pairs.push((key, value));
    }
    Ok(pairs)
}

/// `value` as a value of a `Key=Value;` list: in quotes when it holds a `;` or starts with
/// a quote.
fn quoted(value: &str) -> String {
    if !value.contains(';') && !value.starts_with(['"', '\'']) {
        return value.to_string();
    }
    match value.contains('"') {
        true => format!("'{value}'"),
        false => format!("\"{value}\""),
    }
}

/// `%40` as `@`.
fn percent_decode(text: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        match byte {
            b'%' => {
                let hex = after.get(..2).and_then(|hex| std::str::from_utf8(hex).ok()).context("A % in the URL is not followed by two hex digits")?;
                bytes.push(u8::from_str_radix(hex, 16).with_context(|| format!("%{hex} is not an escaped character"))?);
                rest = &after[2..];
            }
            _ => {
                bytes.push(byte);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).context("The URL's escaped characters are not UTF-8")
}

fn parse_port(text: &str) -> Result<u16> {
    text.trim().parse().with_context(|| format!("{text} is not a port"))
}

/// PostgreSQL's `sslmode`.
fn ssl_mode(value: &str) -> Result<Encryption> {
    match value.to_ascii_lowercase().as_str() {
        "disable" => Ok(Encryption::Off),
        "allow" | "prefer" => Ok(Encryption::Preferred),
        "require" | "verify-ca" | "verify-full" => Ok(Encryption::Required),
        other => bail!("{other} is not an SSL mode"),
    }
}

/// SqlClient's `Encrypt`.
fn encrypt(value: &str) -> Result<Encryption> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "mandatory" | "strict" => Ok(Encryption::Required),
        "false" | "no" | "optional" => Ok(Encryption::Off),
        other => bail!("{other} is not a value of Encrypt"),
    }
}

/// `true`, `yes`, `false` or `no`.
fn flag(value: &str) -> Result<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" => Ok(true),
        "false" | "no" => Ok(false),
        other => bail!("{other} is neither true nor false"),
    }
}

fn non_empty(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_postgres_url() {
        let parsed = ConnectionString::parse("postgresql://app:p%40ss@db.local:6432/crm?sslmode=require").unwrap();
        assert_eq!(parsed.host.as_deref(), Some("db.local"));
        assert_eq!(parsed.port, Some(6432));
        assert_eq!(parsed.user.as_deref(), Some("app"));
        assert_eq!(parsed.password.as_deref(), Some("p@ss"));
        assert_eq!(parsed.database.as_deref(), Some("crm"));
        assert_eq!(parsed.encryption, Some(Encryption::Required));
    }

    #[test]
    fn reads_libpq_keywords() {
        let parsed = ConnectionString::parse("host=db user=app password='a b\\'c' dbname=crm").unwrap();
        assert_eq!(parsed.host.as_deref(), Some("db"));
        assert_eq!(parsed.password.as_deref(), Some("a b'c"));
        assert_eq!(parsed.database.as_deref(), Some("crm"));
        assert_eq!(parsed.port, None);
    }

    #[test]
    fn reads_an_ado_string() {
        let parsed = ConnectionString::parse("Server=tcp:sql01,1444;Initial Catalog=Crm;User ID=sa;Password=\"x;y\";Encrypt=false;TrustServerCertificate=True").unwrap();
        assert_eq!(parsed.host.as_deref(), Some("sql01"));
        assert_eq!(parsed.port, Some(1444));
        assert_eq!(parsed.user.as_deref(), Some("sa"));
        assert_eq!(parsed.password.as_deref(), Some("x;y"));
        assert_eq!(parsed.database.as_deref(), Some("Crm"));
        assert_eq!(parsed.encryption, Some(Encryption::Off));
        assert_eq!(parsed.trust_certificate, Some(true));
    }

    #[test]
    fn reads_an_npgsql_string() {
        let parsed = ConnectionString::parse("Host=db;Port=5433;Username=app;Database=crm;SSL Mode=Prefer").unwrap();
        assert_eq!(parsed.host.as_deref(), Some("db"));
        assert_eq!(parsed.port, Some(5433));
        assert_eq!(parsed.user.as_deref(), Some("app"));
        assert_eq!(parsed.encryption, Some(Encryption::Preferred));
    }

    #[test]
    fn a_written_connection_string_reads_back() {
        let sql_server = ServerConfig {
            engine: Engine::SqlServer,
            host: "sql01".into(),
            port: 1433,
            auth: crate::drivers::config::Auth::Password { user: "sa".into() },
            database: Some("C;RM".into()),
            encryption: Encryption::Required,
            trust_certificate: true,
        };
        let postgres = ServerConfig { engine: Engine::Postgres, host: "db".into(), port: 6432, database: None, encryption: Encryption::Preferred, trust_certificate: false, ..sql_server.clone() };
        assert_eq!(ConnectionString::write(&sql_server), "Server=sql01,1433;Database=\"C;RM\";User Id=sa;Encrypt=true;TrustServerCertificate=true");
        assert_eq!(ConnectionString::write(&postgres), "Host=db;Port=6432;User Id=sa;SSL Mode=Prefer");
        for config in [sql_server, postgres] {
            let parsed = ConnectionString::parse(&ConnectionString::write(&config)).unwrap();
            assert_eq!((parsed.host.as_deref(), parsed.port, parsed.user.as_deref()), (Some(config.host.as_str()), Some(config.port), Some("sa")));
            assert_eq!(parsed.database, config.database);
            assert_eq!(parsed.password, None);
        }
    }

    #[test]
    fn refuses_named_instances() {
        assert!(ConnectionString::parse("Server=sql01\\SQLEXPRESS;User Id=sa").is_err());
    }
}
