//! The artifacts agents publish ([`code_code_core::artifacts`]): web pages of a chat's
//! thread, kept by version on this machine, which code-code serves to the user's browser.

use code_code_core::Ide;
use code_code_core::artifacts::{Artifact, Artifacts};
use code_code_core::runtime::Model;
use serde_json::{Value, json};

use crate::ToolArgs;

pub(super) fn publish_artifact(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let thread = thread_of(args)?;
    let title = args.required_text("title")?;
    let html = match (args.string("html")?, args.path("path")) {
        (Some(html), None) => html.to_string(),
        (None, Some(path)) => {
            anyhow::ensure!(path.is_absolute(), "`path` must be absolute: {}", path.display());
            std::fs::read_to_string(&path).map_err(|e| anyhow::anyhow!("Could not read {}: {e}", path.display()))?
        }
        _ => anyhow::bail!("Give the page as `html` or as the `path` of its file, one of them"),
    };
    let artifact = artifacts()?.publish(thread, title, &html)?;
    Ok(described(ide, &artifact))
}

pub(super) fn list_artifacts(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let artifacts = artifacts()?.list(args.string("thread")?)?;
    Ok(json!({ "artifacts": artifacts.iter().map(|artifact| described(ide, artifact)).collect::<Vec<_>>() }))
}

pub(super) fn get_artifact(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let (thread, name) = (args.required_text("thread")?, args.required_text("name")?);
    let artifacts = artifacts()?;
    if !args.boolean("content", true)? {
        return Ok(described(ide, &artifacts.read(thread, name)?));
    }
    let version = args.number("version").map(u32::try_from).transpose()?;
    let (artifact, html) = artifacts.page(thread, name, version)?;
    let mut described = described(ide, &artifact);
    described["html"] = json!(html);
    Ok(described)
}

/// The thread a call publishes to: its `thread`, the calling agent's when it names none.
fn thread_of(args: &ToolArgs) -> anyhow::Result<&str> {
    args.string("thread")?.ok_or_else(|| anyhow::anyhow!("Give `thread`: only an agent of code-code's chat has one by default"))
}

/// This machine's artifacts.
fn artifacts() -> anyhow::Result<Artifacts> {
    Artifacts::of_this_machine().ok_or_else(|| anyhow::anyhow!("This system has no config folder to keep artifacts in"))
}

/// `artifact` as the tools give it: with the address this machine serves it at.
fn described(ide: &Model<Ide>, artifact: &Artifact) -> Value {
    let port = ide.read().state().borrow().mcp_port();
    let mut described = json!(artifact);
    described["url"] = json!(crate::artifact_url(port, None, &artifact.thread, &artifact.name));
    described
}
