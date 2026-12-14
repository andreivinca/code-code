//! How each engine's SQL quotes names and writes values, for the statements code-code
//! writes itself (editing rows, opening a table).

use std::fmt::Write;

use anyhow::{Result, bail};

use crate::drivers::schema::ObjectName;
use crate::drivers::values::{Value, write_hex};

/// The SQL of an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    SqlServer,
}

impl Dialect {
    /// A name, quoted so that any characters and keywords are taken as they are.
    pub fn quote(self, name: &str) -> String {
        match self {
            Dialect::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
            Dialect::SqlServer => format!("[{}]", name.replace(']', "]]")),
        }
    }

    /// An object's name with its schema, both quoted.
    pub fn qualified(self, object: &ObjectName) -> String {
        format!("{}.{}", self.quote(&object.schema), self.quote(&object.name))
    }

    /// A string literal.
    pub fn string(self, text: &str) -> String {
        let escaped = text.replace('\'', "''");
        match self {
            Dialect::Postgres => format!("'{escaped}'"),
            Dialect::SqlServer => format!("N'{escaped}'"),
        }
    }

    /// The literal that writes `value`.
    pub fn literal(self, value: &Value) -> Result<String> {
        let literal = match value {
            Value::Null => "NULL".to_string(),
            Value::Bool(value) => self.bool(*value).to_string(),
            Value::Int(value) => value.to_string(),
            Value::Float(value) => self.float(*value)?,
            Value::Decimal(text) => decimal(text)?,
            Value::Bytes(bytes) => self.bytes(bytes),
            Value::Array(items) => self.array(items)?,
            Value::Text(_)
            | Value::Uuid(_)
            | Value::Date(_)
            | Value::Time(_)
            | Value::DateTime(_)
            | Value::DateTimeOffset(_)
            | Value::Json(_)
            | Value::Other(_) => self.string(&value.to_string()),
        };
        Ok(literal)
    }

    /// The statement that reads the first `limit` rows of a table or view.
    pub fn select_top(self, object: &ObjectName, limit: usize) -> String {
        let table = self.qualified(object);
        match self {
            Dialect::Postgres => format!("SELECT * FROM {table} LIMIT {limit}"),
            Dialect::SqlServer => format!("SELECT TOP ({limit}) * FROM {table}"),
        }
    }

    fn bool(self, value: bool) -> &'static str {
        match (self, value) {
            (Dialect::Postgres, true) => "TRUE",
            (Dialect::Postgres, false) => "FALSE",
            (Dialect::SqlServer, true) => "1",
            (Dialect::SqlServer, false) => "0",
        }
    }

    fn float(self, value: f64) -> Result<String> {
        if value.is_finite() {
            return Ok(format!("{value:?}"));
        }
        match self {
            Dialect::Postgres => {
                let word = if value.is_nan() {
                    "NaN"
                } else if value > 0.0 {
                    "Infinity"
                } else {
                    "-Infinity"
                };
                Ok(format!("'{word}'::float8"))
            }
            Dialect::SqlServer => bail!("SQL Server has no value for {value}"),
        }
    }

    fn bytes(self, bytes: &[u8]) -> String {
        let mut hex = String::new();
        write_hex(&mut hex, bytes).expect("writing to a string does not fail");
        match self {
            Dialect::Postgres => format!("'\\x{}'::bytea", &hex[2..]),
            Dialect::SqlServer => hex,
        }
    }

    fn array(self, items: &[Value]) -> Result<String> {
        if self == Dialect::SqlServer {
            bail!("SQL Server has no arrays");
        }
        if items.is_empty() {
            return Ok("'{}'".to_string());
        }
        let mut literal = String::from("ARRAY[");
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                literal.push_str(", ");
            }
            write!(literal, "{}", self.literal(item)?).expect("writing to a string does not fail");
        }
        literal.push(']');
        Ok(literal)
    }
}

/// An exact number, checked to be one, so that it can be written without quotes.
fn decimal(text: &str) -> Result<String> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next().unwrap_or_default();
    let all_digits = |part: &str| part.chars().all(|c| c.is_ascii_digit());
    if whole.is_empty() && fraction.is_empty() || !all_digits(whole) || !all_digits(fraction) {
        bail!("{text} is not a number");
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_with_the_engines_quotes() {
        assert_eq!(Dialect::Postgres.quote("Order \"Lines\""), "\"Order \"\"Lines\"\"\"");
        assert_eq!(Dialect::SqlServer.quote("a]b"), "[a]]b]");
        assert_eq!(Dialect::SqlServer.qualified(&ObjectName::new("dbo", "Customers")), "[dbo].[Customers]");
    }

    #[test]
    fn values_are_written_as_literals() {
        assert_eq!(Dialect::Postgres.literal(&Value::Text("it's".into())).unwrap(), "'it''s'");
        assert_eq!(Dialect::SqlServer.literal(&Value::Text("it's".into())).unwrap(), "N'it''s'");
        assert_eq!(Dialect::SqlServer.literal(&Value::Bool(true)).unwrap(), "1");
        assert_eq!(Dialect::Postgres.literal(&Value::Bytes(vec![1, 255])).unwrap(), "'\\x01ff'::bytea");
        assert_eq!(Dialect::SqlServer.literal(&Value::Bytes(vec![1, 255])).unwrap(), "0x01ff");
        assert_eq!(Dialect::Postgres.literal(&Value::Float(1.0)).unwrap(), "1.0");
        assert_eq!(Dialect::Postgres.literal(&Value::Float(f64::NAN)).unwrap(), "'NaN'::float8");
        assert_eq!(Dialect::Postgres.literal(&Value::Array(vec![Value::Int(1), Value::Null])).unwrap(), "ARRAY[1, NULL]");
    }

    #[test]
    fn decimals_must_be_numbers() {
        assert_eq!(Dialect::Postgres.literal(&Value::Decimal("-12.50".into())).unwrap(), "-12.50");
        assert!(Dialect::Postgres.literal(&Value::Decimal("1; DROP TABLE x".into())).is_err());
        assert!(Dialect::Postgres.literal(&Value::Decimal(".".into())).is_err());
    }
}
