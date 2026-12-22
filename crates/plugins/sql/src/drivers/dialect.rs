//! How each engine's SQL quotes names and writes values, for the statements code-code
//! writes itself (editing rows, opening a table).

use crate::drivers::schema::ObjectName;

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

    /// The literal of a column's new or old value, given as text, which the server converts to
    /// the column's type; `None` is no value.
    pub fn literal(self, value: Option<&str>) -> String {
        value.map_or_else(|| "NULL".to_string(), |text| self.string(text))
    }

    /// The statement that reads `columns` (all of them for none) of a table or view, of its
    /// first `limit` rows when given.
    pub fn select(self, object: &ObjectName, columns: &[&str], limit: Option<usize>) -> String {
        let table = self.qualified(object);
        let list = match columns.is_empty() {
            true => "*".to_string(),
            false => columns.iter().map(|column| self.quote(column)).collect::<Vec<_>>().join(",\n       "),
        };
        match (self, limit) {
            (_, None) => format!("SELECT {list}\nFROM {table}"),
            (Dialect::Postgres, Some(limit)) => format!("SELECT {list}\nFROM {table}\nLIMIT {limit}"),
            (Dialect::SqlServer, Some(limit)) => format!("SELECT TOP ({limit}) {list}\nFROM {table}"),
        }
    }

    /// The schema of the objects that queries name without one.
    pub fn default_schema(self) -> &'static str {
        match self {
            Dialect::Postgres => "public",
            Dialect::SqlServer => "dbo",
        }
    }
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
    fn values_are_written_as_strings_or_null() {
        assert_eq!(Dialect::Postgres.literal(Some("it's")), "'it''s'");
        assert_eq!(Dialect::SqlServer.literal(Some("it's")), "N'it''s'");
        assert_eq!(Dialect::SqlServer.literal(None), "NULL");
    }

    #[test]
    fn a_select_reads_the_first_rows_as_the_engine_says_it() {
        let table = ObjectName::new("dbo", "People");
        assert_eq!(Dialect::SqlServer.select(&table, &["Id", "Name"], Some(1000)), "SELECT TOP (1000) [Id],\n       [Name]\nFROM [dbo].[People]");
        assert_eq!(Dialect::Postgres.select(&table, &[], Some(200)), "SELECT *\nFROM \"dbo\".\"People\"\nLIMIT 200");
        assert_eq!(Dialect::Postgres.select(&table, &["Id"], None), "SELECT \"Id\"\nFROM \"dbo\".\"People\"");
    }
}
