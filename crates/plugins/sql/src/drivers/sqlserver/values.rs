//! Reading SQL Server's columns and values as [`Column`]s and [`Value`]s.

use chrono::{DateTime, FixedOffset};
use tiberius::{ColumnData, ColumnType, FromSql};

use crate::drivers::results::Column;
use crate::drivers::values::Value;

pub(super) fn column(column: &tiberius::Column) -> Column {
    Column { name: column.name().to_string(), type_name: type_name(column.column_type()).to_string() }
}

/// The type's name as SQL Server writes it; the wire's variable-length types (`intn`,
/// `floatn`) carry no size, so they read as their family.
fn type_name(column_type: ColumnType) -> &'static str {
    match column_type {
        ColumnType::Null => "null",
        ColumnType::Bit | ColumnType::Bitn => "bit",
        ColumnType::Int1 => "tinyint",
        ColumnType::Int2 => "smallint",
        ColumnType::Int4 => "int",
        ColumnType::Int8 => "bigint",
        ColumnType::Intn => "int",
        ColumnType::Float4 => "real",
        ColumnType::Float8 | ColumnType::Floatn => "float",
        ColumnType::Money | ColumnType::Money4 => "money",
        ColumnType::Datetime4 => "smalldatetime",
        ColumnType::Datetime | ColumnType::Datetimen => "datetime",
        ColumnType::Daten => "date",
        ColumnType::Timen => "time",
        ColumnType::Datetime2 => "datetime2",
        ColumnType::DatetimeOffsetn => "datetimeoffset",
        ColumnType::Guid => "uniqueidentifier",
        ColumnType::Decimaln => "decimal",
        ColumnType::Numericn => "numeric",
        ColumnType::BigVarBin => "varbinary",
        ColumnType::BigBinary => "binary",
        ColumnType::BigVarChar => "varchar",
        ColumnType::BigChar => "char",
        ColumnType::NVarchar => "nvarchar",
        ColumnType::NChar => "nchar",
        ColumnType::Xml => "xml",
        ColumnType::Udt => "udt",
        ColumnType::Text => "text",
        ColumnType::NText => "ntext",
        ColumnType::Image => "image",
        ColumnType::SSVariant => "sql_variant",
    }
}

pub(super) fn value(data: &ColumnData<'static>) -> Value {
    match data {
        ColumnData::U8(value) => value.map_or(Value::Null, |value| Value::Int(value.into())),
        ColumnData::I16(value) => value.map_or(Value::Null, |value| Value::Int(value.into())),
        ColumnData::I32(value) => value.map_or(Value::Null, |value| Value::Int(value.into())),
        ColumnData::I64(value) => value.map_or(Value::Null, Value::Int),
        ColumnData::F32(value) => value.map_or(Value::Null, |value| Value::Float(value.into())),
        ColumnData::F64(value) => value.map_or(Value::Null, Value::Float),
        ColumnData::Bit(value) => value.map_or(Value::Null, Value::Bool),
        ColumnData::String(value) => value.as_ref().map_or(Value::Null, |text| Value::Text(text.to_string())),
        ColumnData::Guid(value) => value.map_or(Value::Null, Value::Uuid),
        ColumnData::Binary(value) => value.as_ref().map_or(Value::Null, |bytes| Value::Bytes(bytes.to_vec())),
        ColumnData::Numeric(value) => value.map_or(Value::Null, |number| Value::Decimal(number.to_string())),
        ColumnData::Xml(value) => value.as_ref().map_or(Value::Null, |xml| Value::Other(xml.to_string())),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => convert(data, Value::DateTime),
        ColumnData::Date(_) => convert(data, Value::Date),
        ColumnData::Time(_) => convert(data, Value::Time),
        ColumnData::DateTimeOffset(_) => convert(data, |moment: DateTime<FixedOffset>| Value::DateTimeOffset(moment)),
    }
}

/// A date or time through chrono, which tiberius converts to.
fn convert<'a, T: FromSql<'a>>(data: &'a ColumnData<'static>, wrap: impl FnOnce(T) -> Value) -> Value {
    match T::from_sql(data) {
        Ok(Some(value)) => wrap(value),
        Ok(None) => Value::Null,
        Err(error) => Value::Other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn dates_and_numbers_become_values() {
        let moment = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap().and_hms_opt(15, 40, 51).unwrap();
        let data = ColumnData::DateTime2(Some(tiberius::time::DateTime2::new(
            tiberius::time::Date::new((moment.date() - NaiveDate::from_ymd_opt(1, 1, 1).unwrap()).num_days() as u32),
            tiberius::time::Time::new((15 * 3600 + 40 * 60 + 51) * 10_000_000, 7),
        )));
        assert_eq!(value(&data), Value::DateTime(moment));
        assert_eq!(value(&ColumnData::I32(None)), Value::Null);
        assert_eq!(value(&ColumnData::Numeric(Some(tiberius::numeric::Numeric::new_with_scale(1250, 2)))), Value::Decimal("12.50".into()));
    }
}
