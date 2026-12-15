//! The user's clipboard, for an agent asked to copy something: what it copies goes
//! where a terminal program's copy goes, to every window that shows this machine.

use code_code_core::Ide;
use code_code_core::events::Event;
use code_code_core::runtime::Model;
use serde_json::{Value, json};

use crate::ToolArgs;

pub(super) fn copy_to_clipboard(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let text = args.required_string("text")?;
    anyhow::ensure!(!text.is_empty(), "`text` is empty");
    ide.read().events().emit(Event::CopyToClipboard(text.to_string()));
    Ok(json!({ "copied_characters": text.chars().count() }))
}
