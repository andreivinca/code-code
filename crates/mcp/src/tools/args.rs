//! The arguments of a tool call, as handlers read them.

use std::path::{Path, PathBuf};

use code_code_core::ide::ThreadBinding;
use code_code_core::paths;
use serde_json::Value;

/// The arguments of a tool call, read by name, and the workspace of the thread whose
/// agent made the call, when it works in one its chat bound it to.
pub struct ToolArgs(Value, Option<ThreadBinding>);

impl ToolArgs {
    pub fn new(arguments: Value) -> Self {
        Self(arguments, None)
    }

    /// The same arguments, from the agent of the thread bound to `binding`.
    pub(crate) fn in_thread(self, binding: ThreadBinding) -> Self {
        Self(self.0, Some(binding))
    }

    /// The same arguments with `key` set to `value`; arguments that are no object stay
    /// as they are.
    pub(crate) fn with_text(self, key: &str, value: String) -> Self {
        let Self(mut arguments, thread) = self;
        if let Some(named) = arguments.as_object_mut() {
            named.insert(key.to_string(), Value::String(value));
        }
        Self(arguments, thread)
    }

    /// The binding of the thread whose agent made the call, when it has one: calls on its
    /// project act on the workspace the thread works in.
    pub(crate) fn thread(&self) -> Option<&ThreadBinding> {
        self.1.as_ref()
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

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    /// Like [`Self::flag`], but an error when the argument is not a boolean.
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
