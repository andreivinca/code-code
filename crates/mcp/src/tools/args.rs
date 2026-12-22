//! The arguments of a tool call, as handlers read them.

use std::path::{Path, PathBuf};

use code_code_core::paths;
use serde_json::Value;

/// The arguments of a tool call, read by name, as its caller gave them.
pub struct ToolArgs(Value);

impl ToolArgs {
    pub fn new(arguments: Value) -> Self {
        Self(arguments)
    }

    /// The same arguments with `key` set to `value`; arguments that are no object stay
    /// as they are.
    pub(crate) fn with_text(self, key: &str, value: String) -> Self {
        let Self(mut arguments) = self;
        if let Some(named) = arguments.as_object_mut() {
            named.insert(key.to_string(), Value::String(value));
        }
        Self(arguments)
    }

    /// A string argument; a blank one counts as not given.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
    }

    pub fn required_text(&self, key: &str) -> anyhow::Result<&str> {
        self.text(key).ok_or_else(|| anyhow::anyhow!("`{key}` is required"))
    }

    /// A string argument exactly as sent, blank included; an error when it is not a string.
    pub fn string(&self, key: &str) -> anyhow::Result<Option<&str>> {
        self.0.get(key).map(|value| value.as_str().ok_or_else(|| anyhow::anyhow!("`{key}` must be a string"))).transpose()
    }

    /// A required string argument exactly as sent, blank included.
    pub fn required_string(&self, key: &str) -> anyhow::Result<&str> {
        self.string(key)?.ok_or_else(|| anyhow::anyhow!("`{key}` is required"))
    }

    /// A path argument, with its separators and dot segments normalized; a blank one counts as not given.
    pub fn path(&self, key: &str) -> Option<PathBuf> {
        self.text(key).map(|path| paths::normalize(Path::new(path)))
    }

    /// A required path argument, with its separators and dot segments normalized.
    pub fn required_path(&self, key: &str) -> anyhow::Result<PathBuf> {
        self.path(key).ok_or_else(|| anyhow::anyhow!("`{key}` is required"))
    }

    /// A true or false argument; an error when it is something else.
    pub fn boolean(&self, key: &str, default: bool) -> anyhow::Result<bool> {
        match self.0.get(key) {
            None => Ok(default),
            Some(value) => value.as_bool().ok_or_else(|| anyhow::anyhow!("`{key}` must be a boolean")),
        }
    }

    pub fn required_boolean(&self, key: &str) -> anyhow::Result<bool> {
        anyhow::ensure!(self.0.get(key).is_some(), "`{key}` is required");
        self.boolean(key, false)
    }

    pub fn number(&self, key: &str) -> Option<u64> {
        self.0.get(key).and_then(Value::as_u64)
    }

    /// A whole number argument that counts or places things: a line, an index, how many.
    pub fn count(&self, key: &str) -> Option<usize> {
        self.number(key).and_then(|count| usize::try_from(count).ok())
    }

    /// A required zero-based index; `what` says in the error what it is an index of.
    pub fn required_index(&self, key: &str, what: &str) -> anyhow::Result<usize> {
        self.count(key).ok_or_else(|| anyhow::anyhow!("`{key}` is required: a zero-based {what}"))
    }

    /// The required `line` and `column` of a place in a file.
    pub fn required_place(&self) -> anyhow::Result<(usize, usize)> {
        let line = self.count("line").ok_or_else(|| anyhow::anyhow!("`line` is required"))?;
        let column = self.count("column").ok_or_else(|| anyhow::anyhow!("`column` is required"))?;
        Ok((line, column))
    }

    /// An argument that may be of several types, as sent.
    pub fn value(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// Every argument, as sent.
    pub fn all(&self) -> &Value {
        &self.0
    }

    /// The `options` argument: run menu choices by section.
    pub fn run_options(&self) -> anyhow::Result<Vec<(String, String)>> {
        let Some(options) = self.0.get("options") else {
            return Ok(Vec::new());
        };
        let options = options.as_object().ok_or_else(|| anyhow::anyhow!("`options` must be an object of section: choice"))?;
        options
            .iter()
            .map(|(section, choice)| {
                let choice = choice.as_str().ok_or_else(|| anyhow::anyhow!("The choice for {section} must be a string"))?;
                Ok((section.clone(), choice.to_string()))
            })
            .collect()
    }
}

/// `value` as the text of a field or a cell: a string as it is, a number or a boolean as
/// JSON writes it; `None` for null.
pub fn field_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}
