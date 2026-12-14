//! Reading any PostgreSQL value as a [`Value`]: the types a grid knows are decoded from the
//! binary format the server sends; arrays and domains through their elements' type; any
//! other type as its text when it is text, else as its bytes.

use std::error::Error;
use std::fmt::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use tokio_postgres::types::{FromSql, Kind, Type};
use uuid::Uuid;

use crate::drivers::values::Value;

type DecodeError = Box<dyn Error + Sync + Send>;

/// A cell of a row, whatever its type.
pub(super) struct Cell(pub(super) Value);

impl<'a> FromSql<'a> for Cell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, DecodeError> {
        Ok(Cell(read(ty, raw).unwrap_or_else(|_| fallback(ty, raw))))
    }

    fn from_sql_null(_: &Type) -> Result<Self, DecodeError> {
        Ok(Cell(Value::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

fn read(ty: &Type, raw: &[u8]) -> Result<Value, DecodeError> {
    match ty.kind() {
        Kind::Array(_) => {
            let items = Vec::<Cell>::from_sql(ty, raw)?;
            return Ok(Value::Array(items.into_iter().map(|cell| cell.0).collect()));
        }
        Kind::Domain(inner) => return read(inner, raw),
        Kind::Enum(_) => return Ok(Value::Text(text(raw)?)),
        _ => {}
    }
    let value = match *ty {
        Type::BOOL => Value::Bool(bool::from_sql(ty, raw)?),
        Type::INT2 => Value::Int(i16::from_sql(ty, raw)?.into()),
        Type::INT4 => Value::Int(i32::from_sql(ty, raw)?.into()),
        Type::INT8 => Value::Int(i64::from_sql(ty, raw)?),
        Type::OID => Value::Int(u32::from_sql(ty, raw)?.into()),
        Type::FLOAT4 => Value::Float(f32::from_sql(ty, raw)?.into()),
        Type::FLOAT8 => Value::Float(f64::from_sql(ty, raw)?),
        Type::NUMERIC => Value::Decimal(numeric(raw)?),
        Type::MONEY => Value::Decimal(money(i64::from_sql(&Type::INT8, raw)?)),
        Type::CHAR => Value::Text(char::from(*raw.first().ok_or("an empty \"char\"")?).to_string()),
        Type::UUID => Value::Uuid(Uuid::from_sql(ty, raw)?),
        Type::JSON => Value::Json(text(raw)?),
        Type::JSONB => Value::Json(text(raw.get(1..).ok_or("an empty jsonb")?)?),
        Type::BYTEA => Value::Bytes(raw.to_vec()),
        Type::DATE => Value::Date(NaiveDate::from_sql(ty, raw)?),
        Type::TIME => Value::Time(NaiveTime::from_sql(ty, raw)?),
        Type::TIMESTAMP => Value::DateTime(NaiveDateTime::from_sql(ty, raw)?),
        Type::TIMESTAMPTZ => Value::DateTimeOffset(DateTime::<Utc>::from_sql(ty, raw)?.fixed_offset()),
        Type::INTERVAL => Value::Other(interval(raw)?),
        Type::INET | Type::CIDR => Value::Other(inet(raw)?),
        Type::VOID => Value::Null,
        _ => Value::Text(text(raw)?),
    };
    Ok(value)
}

/// A value that could not be decoded: dates beyond chrono's (`infinity`), text, or bytes.
fn fallback(ty: &Type, raw: &[u8]) -> Value {
    let infinite = match *ty {
        Type::DATE => raw.try_into().ok().map(i32::from_be_bytes).and_then(|days| infinity(days == i32::MAX, days == i32::MIN)),
        Type::TIMESTAMP | Type::TIMESTAMPTZ => raw.try_into().ok().map(i64::from_be_bytes).and_then(|micros| infinity(micros == i64::MAX, micros == i64::MIN)),
        _ => None,
    };
    if let Some(word) = infinite {
        return Value::Other(word.to_string());
    }
    match std::str::from_utf8(raw) {
        Ok(text) if !text.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) => Value::Other(text.to_string()),
        _ => Value::Bytes(raw.to_vec()),
    }
}

fn infinity(positive: bool, negative: bool) -> Option<&'static str> {
    if positive {
        return Some("infinity");
    }
    if negative {
        return Some("-infinity");
    }
    None
}

fn text(raw: &[u8]) -> Result<String, DecodeError> {
    Ok(std::str::from_utf8(raw)?.to_string())
}

/// A `numeric` as its digits: base-10000 groups, the weight of the first, its sign and how
/// many decimals it shows.
fn numeric(raw: &[u8]) -> Result<String, DecodeError> {
    let word = |index: usize| -> Result<u16, DecodeError> {
        let bytes = raw.get(index * 2..index * 2 + 2).ok_or("a short numeric")?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    };
    let count = word(0)? as usize;
    let weight = word(1)? as i16 as i32;
    let sign = word(2)?;
    let scale = word(3)? as usize;
    match sign {
        0xC000 => return Ok("NaN".to_string()),
        0xD000 => return Ok("Infinity".to_string()),
        0xF000 => return Ok("-Infinity".to_string()),
        _ => {}
    }
    let digits = (0..count).map(|index| word(4 + index)).collect::<Result<Vec<_>, _>>()?;
    let group = |index: i32| -> u16 {
        if index < 0 {
            return 0;
        }
        digits.get(index as usize).copied().unwrap_or(0)
    };
    let mut out = String::new();
    if sign == 0x4000 {
        out.push('-');
    }
    if weight < 0 {
        out.push('0');
    }
    for index in 0..=weight {
        if index == 0 {
            write!(out, "{}", group(index))?;
        } else {
            write!(out, "{:04}", group(index))?;
        }
    }
    if scale > 0 {
        let mut fraction = String::new();
        let mut index = weight + 1;
        while fraction.len() < scale {
            write!(fraction, "{:04}", group(index))?;
            index += 1;
        }
        fraction.truncate(scale);
        out.push('.');
        out.push_str(&fraction);
    }
    Ok(out)
}

/// `money`, a count of cents.
fn money(cents: i64) -> String {
    format!("{}{}.{:02}", sign(cents < 0), (cents / 100).unsigned_abs(), (cents % 100).unsigned_abs())
}

/// The sign written before a negative number.
fn sign(negative: bool) -> &'static str {
    match negative {
        true => "-",
        false => "",
    }
}

/// An `interval` as PostgreSQL writes it: `1 year 2 mons 3 days 04:05:06`.
fn interval(raw: &[u8]) -> Result<String, DecodeError> {
    if raw.len() != 16 {
        return Err("an interval of the wrong size".into());
    }
    let micros = i64::from_be_bytes(raw[0..8].try_into()?);
    let days = i32::from_be_bytes(raw[8..12].try_into()?);
    let months = i32::from_be_bytes(raw[12..16].try_into()?);
    let mut parts = Vec::new();
    let mut part = |count: i32, one: &str, many: &str| {
        if count != 0 {
            let unit = match count.abs() {
                1 => one,
                _ => many,
            };
            parts.push(format!("{count} {unit}"));
        }
    };
    part(months / 12, "year", "years");
    part(months % 12, "mon", "mons");
    part(days, "day", "days");
    if micros != 0 || parts.is_empty() {
        let total = micros.unsigned_abs();
        let seconds = total / 1_000_000;
        let mut time = format!("{}{:02}:{:02}:{:02}", sign(micros < 0), seconds / 3600, seconds / 60 % 60, seconds % 60);
        let fraction = total % 1_000_000;
        if fraction != 0 {
            time.push_str(format!(".{fraction:06}").trim_end_matches('0'));
        }
        parts.push(time);
    }
    Ok(parts.join(" "))
}

/// An `inet` or `cidr`: the address, and its mask when it is not the whole address.
fn inet(raw: &[u8]) -> Result<String, DecodeError> {
    let [family, bits, is_cidr, length, address @ ..] = raw else {
        return Err("a short inet".into());
    };
    let address: IpAddr = match (family, *length as usize, address.len()) {
        (2, 4, 4) => Ipv4Addr::from(<[u8; 4]>::try_from(address)?).into(),
        (3, 16, 16) => Ipv6Addr::from(<[u8; 16]>::try_from(address)?).into(),
        _ => return Err("an inet of an unknown family".into()),
    };
    let full = match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    };
    if *is_cidr == 1 || *bits != full {
        return Ok(format!("{address}/{bits}"));
    }
    Ok(address.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numeric_bytes(weight: i16, sign: u16, scale: u16, digits: &[u16]) -> Vec<u8> {
        let mut raw = Vec::new();
        for word in [digits.len() as u16, weight as u16, sign, scale].into_iter().chain(digits.iter().copied()) {
            raw.extend_from_slice(&word.to_be_bytes());
        }
        raw
    }

    #[test]
    fn numerics_keep_their_digits_and_scale() {
        assert_eq!(numeric(&numeric_bytes(1, 0, 2, &[1, 2345, 6700])).unwrap(), "12345.67");
        assert_eq!(numeric(&numeric_bytes(-1, 0x4000, 4, &[50])).unwrap(), "-0.0050");
        assert_eq!(numeric(&numeric_bytes(0, 0, 0, &[])).unwrap(), "0");
        assert_eq!(numeric(&numeric_bytes(2, 0, 0, &[1])).unwrap(), "100000000");
        assert_eq!(numeric(&numeric_bytes(0, 0xC000, 0, &[])).unwrap(), "NaN");
    }

    #[test]
    fn intervals_read_as_postgres_writes_them() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&(3_723_500_000i64).to_be_bytes());
        raw.extend_from_slice(&2i32.to_be_bytes());
        raw.extend_from_slice(&14i32.to_be_bytes());
        assert_eq!(interval(&raw).unwrap(), "1 year 2 mons 2 days 01:02:03.5");
    }

    #[test]
    fn addresses_show_their_mask_only_when_partial() {
        assert_eq!(inet(&[2, 32, 0, 4, 10, 0, 0, 1]).unwrap(), "10.0.0.1");
        assert_eq!(inet(&[2, 24, 1, 4, 10, 0, 0, 0]).unwrap(), "10.0.0.0/24");
    }

    #[test]
    fn money_is_cents() {
        assert_eq!(money(-1205), "-12.05");
        assert_eq!(money(5), "0.05");
    }

    #[test]
    fn infinite_timestamps_are_named() {
        assert_eq!(fallback(&Type::TIMESTAMP, &i64::MAX.to_be_bytes()), Value::Other("infinity".into()));
    }
}
