//! What a view of the editor stands for, as its key says, so it can be refreshed and its
//! changes applied: the rows of a table, or the design of a table or view.

use std::fmt;

use anyhow::{Result, bail};
use crate::drivers::schema::{ObjectKind, ObjectName};

use crate::tree::{SEPARATOR, kind_name, kind_of};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ViewKey {
    /// The first rows of a table, to edit.
    Data { database: String, object: ObjectName },
    /// The columns of a table, to change, or of a view, to read.
    Design { database: String, kind: ObjectKind, object: ObjectName },
}

impl ViewKey {
    /// The view a key stands for; an error for a query's results, which are not read again.
    pub(crate) fn parse(key: &str) -> Result<Self> {
        let parts: Vec<&str> = key.split(SEPARATOR).collect();
        match parts.as_slice() {
            ["data", database, schema, name] => Ok(ViewKey::Data { database: database.to_string(), object: ObjectName::new(*schema, *name) }),
            ["design", database, kind, schema, name] => Ok(ViewKey::Design { database: database.to_string(), kind: kind_of(kind)?, object: ObjectName::new(*schema, *name) }),
            _ => bail!("These results are not read again; run the query again"),
        }
    }
}

impl fmt::Display for ViewKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<&str> = match self {
            ViewKey::Data { database, object } => vec!["data", database, &object.schema, &object.name],
            ViewKey::Design { database, kind, object } => vec!["design", database, kind_name(*kind), &object.schema, &object.name],
        };
        f.write_str(&parts.join(&SEPARATOR.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_say_what_views_are() {
        let keys = [
            ViewKey::Data { database: "CRM".into(), object: ObjectName::new("dbo", "Customers") },
            ViewKey::Design { database: "CRM".into(), kind: ObjectKind::View, object: ObjectName::new("dbo", "Active") },
        ];
        for key in keys {
            assert_eq!(ViewKey::parse(&key.to_string()).unwrap(), key);
        }
        assert!(ViewKey::parse("results:Query 1.sql:0").is_err());
    }
}
