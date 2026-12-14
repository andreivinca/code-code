//! A value of a result's cell, the same for every engine, and how it reads as text.

use std::fmt::{self, Display, Write};

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A cell's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// An exact number, as the server wrote it (`numeric`, `decimal`, `money`).
    Decimal(String),
    Text(String),
    Bytes(Vec<u8>),
    Uuid(Uuid),
    Date(NaiveDate),
    Time(NaiveTime),
    DateTime(NaiveDateTime),
    /// A moment with its offset from UTC (`timestamptz`, `datetimeoffset`).
    DateTimeOffset(DateTime<FixedOffset>),
    /// JSON's text (`json`, `jsonb`).
    Json(String),
    Array(Vec<Value>),
    /// A value of a type read only as text (an interval, a network address, XML...).
    Other(String),
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Whether the value is a number, which a grid aligns to the right.
    pub fn is_number(&self) -> bool {
        matches!(self, Value::Int(_) | Value::Float(_) | Value::Decimal(_))
    }
}

impl Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => f.write_str("NULL"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::Int(value) => write!(f, "{value}"),
            Value::Float(value) => write!(f, "{value}"),
            Value::Decimal(text) | Value::Text(text) | Value::Json(text) | Value::Other(text) => f.write_str(text),
            Value::Bytes(bytes) => write_hex(f, bytes),
            Value::Uuid(value) => write!(f, "{value}"),
            Value::Date(value) => write!(f, "{}", value.format("%Y-%m-%d")),
            Value::Time(value) => write!(f, "{}", value.format("%H:%M:%S%.f")),
            Value::DateTime(value) => write!(f, "{}", value.format("%Y-%m-%d %H:%M:%S%.f")),
            Value::DateTimeOffset(value) => write!(f, "{}", value.format("%Y-%m-%d %H:%M:%S%.f%:z")),
            Value::Array(items) => {
                f.write_char('{')?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_char(',')?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_char('}')
            }
        }
    }
}

/// Bytes as `0x` and their hexadecimal digits.
pub(crate) fn write_hex(out: &mut impl Write, bytes: &[u8]) -> fmt::Result {
    out.write_str("0x")?;
    for byte in bytes {
        write!(out, "{byte:02x}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_as_a_grid_shows_them() {
        assert_eq!(Value::Null.to_string(), "NULL");
        assert_eq!(Value::Bytes(vec![0xde, 0xad, 0x01]).to_string(), "0xdead01");
        let date = NaiveDate::from_ymd_opt(2026, 12, 13).unwrap();
        assert_eq!(Value::DateTime(date.and_hms_opt(9, 5, 0).unwrap()).to_string(), "2026-12-13 09:05:00");
        assert_eq!(Value::Array(vec![Value::Int(1), Value::Null]).to_string(), "{1,NULL}");
    }
}
