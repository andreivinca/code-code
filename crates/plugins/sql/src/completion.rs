//! What a query may type next: keywords, the database's tables, views and functions, the
//! columns of the tables the query names, the columns of a table after its name or alias
//! and a dot, and the objects of a schema after its name and a dot.

use std::sync::Arc;

use anyhow::Result;
use code_code_core::plugin::view::Completion;
use crate::drivers::Dialect;
use crate::drivers::schema::{ObjectKind, ObjectName, SchemaObject};

use crate::session::Session;

const KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "NULL", "IS", "IN", "EXISTS", "BETWEEN", "LIKE", "AS", "ON", "JOIN", "INNER", "LEFT", "RIGHT", "FULL", "OUTER",
    "CROSS", "GROUP", "BY", "ORDER", "ASC", "DESC", "HAVING", "DISTINCT", "UNION", "ALL", "EXCEPT", "INTERSECT", "INSERT", "INTO", "VALUES", "UPDATE", "SET",
    "DELETE", "CREATE", "ALTER", "DROP", "TABLE", "VIEW", "INDEX", "PROCEDURE", "FUNCTION", "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "DEFAULT", "CONSTRAINT",
    "UNIQUE", "CHECK", "CASE", "WHEN", "THEN", "ELSE", "END", "WITH", "BEGIN", "COMMIT", "ROLLBACK", "TRANSACTION", "COUNT", "SUM", "AVG", "MIN", "MAX", "CAST",
    "COALESCE", "TRUNCATE", "GRANT", "REVOKE",
];

const POSTGRES_KEYWORDS: &[&str] = &["LIMIT", "OFFSET", "RETURNING", "ILIKE", "SERIAL", "NOW", "CALL", "EXPLAIN", "ANALYZE"];

const SQL_SERVER_KEYWORDS: &[&str] = &["TOP", "GO", "EXEC", "DECLARE", "NOLOCK", "IDENTITY", "GETDATE", "ISNULL", "OUTPUT", "MERGE", "PRINT", "USE"];

/// The keywords after which a table is named.
const TABLE_KEYWORDS: &[&str] = &["FROM", "JOIN", "UPDATE", "INTO", "TABLE"];

/// A table the query names, and what it calls it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TableRef {
    schema: Option<String>,
    name: String,
    alias: Option<String>,
}

/// A word of a query: a name, unquoted, or a sign.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Name(String),
    Sign(char),
}

/// What may be typed at byte `offset` of `text`, a query of `database`.
pub(crate) async fn completions(session: &Arc<Session>, text: &str, offset: usize, database: Option<String>) -> Result<Vec<Completion>> {
    let dialect = session.dialect();
    let (qualifier, prefix) = word_at(text, offset);
    let Some(database) = database.or_else(|| session.default_database()) else {
        return Ok(filter(keywords(dialect), &prefix));
    };
    let objects = session.objects(&database).await?;
    let split = floor_char_boundary(text, offset);
    let references = references(&text[..split], &text[split..]);
    let mut completions = Vec::new();
    match qualifier {
        Some(qualifier) => {
            let table = references.iter().find(|reference| reference.alias.as_deref().unwrap_or(&reference.name).eq_ignore_ascii_case(&qualifier));
            let table = table.and_then(|reference| resolve(&objects, reference));
            match table {
                Some(object) => completions.extend(columns(session, &database, dialect, object).await?),
                None => completions.extend(objects.iter().filter(|object| object.name.schema.eq_ignore_ascii_case(&qualifier)).map(|object| object_completion(dialect, object, false))),
            }
        }
        None => {
            for object in references.iter().filter_map(|reference| resolve(&objects, reference)) {
                completions.extend(columns(session, &database, dialect, object).await?);
            }
            completions.extend(objects.iter().filter(|object| object.kind != ObjectKind::Procedure).map(|object| object_completion(dialect, object, true)));
            completions.extend(keywords(dialect));
        }
    }
    Ok(filter(completions, &prefix))
}

/// The completions that start with `prefix`, whatever their case.
fn filter(completions: Vec<Completion>, prefix: &str) -> Vec<Completion> {
    let prefix = prefix.to_lowercase();
    completions.into_iter().filter(|completion| completion.label.to_lowercase().starts_with(&prefix)).collect()
}

fn keywords(dialect: Dialect) -> Vec<Completion> {
    let own = match dialect {
        Dialect::Postgres => POSTGRES_KEYWORDS,
        Dialect::SqlServer => SQL_SERVER_KEYWORDS,
    };
    KEYWORDS.iter().chain(own).map(|keyword| Completion { label: keyword.to_string(), kind: "keyword".into(), detail: String::new(), insert: None }).collect()
}

/// A table, view or function; with its schema when `qualified` and the schema is not the
/// usual one.
fn object_completion(dialect: Dialect, object: &SchemaObject, qualified: bool) -> Completion {
    let kind = match object.kind {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::Procedure => "procedure",
        ObjectKind::Function => "function",
    };
    let quoted = name(dialect, &object.name.name);
    let usual = matches!(object.name.schema.as_str(), "public" | "dbo");
    let insert = match qualified && !usual {
        true => format!("{}.{quoted}", name(dialect, &object.name.schema)),
        false => quoted,
    };
    let insert = Some(insert).filter(|insert| insert != &object.name.name);
    Completion { label: object.name.name.clone(), kind: kind.into(), detail: format!("{} · {kind}", object.name.schema), insert }
}

/// The columns of `object`.
async fn columns(session: &Arc<Session>, database: &str, dialect: Dialect, object: &ObjectName) -> Result<Vec<Completion>> {
    let columns = session.columns(database, object).await?;
    Ok(columns
        .iter()
        .map(|column| {
            let insert = Some(name(dialect, &column.name)).filter(|insert| insert != &column.name);
            Completion { label: column.name.clone(), kind: "column".into(), detail: format!("{} · {}", column.data_type, object.name), insert }
        })
        .collect())
}

/// `name` as a query writes it: quoted when it must be.
fn name(dialect: Dialect, name: &str) -> String {
    let mut chars = name.chars();
    let starts = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    let plain = starts
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && match dialect {
            Dialect::Postgres => !name.chars().any(char::is_uppercase),
            Dialect::SqlServer => true,
        };
    match plain {
        true => name.to_string(),
        false => dialect.quote(name),
    }
}

/// The object `reference` names: in its schema, else the first of its name.
fn resolve<'a>(objects: &'a [SchemaObject], reference: &TableRef) -> Option<&'a ObjectName> {
    let matches = |object: &&SchemaObject| {
        object.name.name.eq_ignore_ascii_case(&reference.name) && reference.schema.as_ref().is_none_or(|schema| object.name.schema.eq_ignore_ascii_case(schema))
    };
    objects.iter().find(matches).map(|object| &object.name)
}

/// The name being typed before byte `offset` of `text`, and the name before its dot.
fn word_at(text: &str, offset: usize) -> (Option<String>, String) {
    let before = &text[..floor_char_boundary(text, offset)];
    let start = before.char_indices().rev().take_while(|(_, c)| is_name_char(*c)).last().map_or(before.len(), |(index, _)| index);
    let prefix = before[start..].to_string();
    let Some(head) = before[..start].strip_suffix('.') else {
        return (None, prefix);
    };
    let qualifier = match tokens(head).pop() {
        Some(Token::Name(name)) => Some(name),
        _ => None,
    };
    (qualifier, prefix)
}

fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '@' || c == '#'
}

/// The tables the query names, before the place being typed and after it.
fn references(before: &str, after: &str) -> Vec<TableRef> {
    let mut found = table_refs(&tokens(before));
    found.extend(table_refs(&tokens(after)));
    found
}

/// The tables named after `FROM`, `JOIN` and the like, with their aliases.
fn table_refs(tokens: &[Token]) -> Vec<TableRef> {
    let mut found = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let after_keyword = matches!(&tokens[index], Token::Name(word) if TABLE_KEYWORDS.iter().any(|keyword| word.eq_ignore_ascii_case(keyword)));
        index += 1;
        if !after_keyword {
            continue;
        }
        while let Some((reference, next)) = table_ref(tokens, index) {
            found.push(reference);
            index = next;
            if tokens.get(index) != Some(&Token::Sign(',')) {
                break;
            }
            index += 1;
        }
    }
    found
}

/// The table named at token `index`: `[schema.]name [[AS] alias]`, and the token after it.
fn table_ref(tokens: &[Token], index: usize) -> Option<(TableRef, usize)> {
    let name_at = |at: usize| match tokens.get(at) {
        Some(Token::Name(name)) if !is_keyword(name) => Some(name.clone()),
        _ => None,
    };
    let first = name_at(index)?;
    let (schema, name, mut next) = match (tokens.get(index + 1), name_at(index + 2)) {
        (Some(Token::Sign('.')), Some(name)) => (Some(first), name, index + 3),
        _ => (None, first, index + 1),
    };
    if matches!(tokens.get(next), Some(Token::Name(word)) if word.eq_ignore_ascii_case("AS")) {
        next += 1;
    }
    let alias = name_at(next);
    if alias.is_some() {
        next += 1;
    }
    Some((TableRef { schema, name, alias }, next))
}

fn is_keyword(word: &str) -> bool {
    KEYWORDS.iter().chain(POSTGRES_KEYWORDS).chain(SQL_SERVER_KEYWORDS).any(|keyword| word.eq_ignore_ascii_case(keyword))
}

/// The names and signs of `text`, without its strings and comments; quoted names unquoted.
fn tokens(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                }
            }
            '"' | '[' => {
                let close = match c {
                    '"' => '"',
                    _ => ']',
                };
                let name: String = chars.by_ref().take_while(|c| *c != close).collect();
                tokens.push(Token::Name(name));
            }
            '-' if chars.peek() == Some(&'-') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            c if is_name_char(c) => {
                let mut name = c.to_string();
                while let Some(&next) = chars.peek()
                    && is_name_char(next)
                {
                    name.push(next);
                    chars.next();
                }
                tokens.push(Token::Name(name));
            }
            c if c.is_whitespace() => {}
            c => tokens.push(Token::Sign(c)),
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(schema: Option<&str>, name: &str, alias: Option<&str>) -> TableRef {
        TableRef { schema: schema.map(str::to_string), name: name.into(), alias: alias.map(str::to_string) }
    }

    #[test]
    fn queries_name_their_tables_and_aliases() {
        let query = "SELECT c. FROM dbo.Customers AS c, People JOIN [Sales Orders] o ON o.Id = c.Id WHERE x = 'FROM y'";
        assert_eq!(
            references(query, ""),
            [reference(Some("dbo"), "Customers", Some("c")), reference(None, "People", None), reference(None, "Sales Orders", Some("o"))]
        );
    }

    #[test]
    fn the_word_typed_and_its_qualifier() {
        assert_eq!(word_at("SELECT c.Na", 11), (Some("c".into()), "Na".into()));
        assert_eq!(word_at("SELECT [my t].", 14), (Some("my t".into()), String::new()));
        assert_eq!(word_at("SELECT na", 9), (None, "na".into()));
        assert_eq!(word_at("SELECT ", 7), (None, String::new()));
    }

    #[test]
    fn names_are_quoted_when_they_must_be() {
        assert_eq!(name(Dialect::Postgres, "customers"), "customers");
        assert_eq!(name(Dialect::Postgres, "Customers"), "\"Customers\"");
        assert_eq!(name(Dialect::SqlServer, "Customers"), "Customers");
        assert_eq!(name(Dialect::SqlServer, "Sales Orders"), "[Sales Orders]");
    }
}
