//! Where new threads of the scripted machine's projects can work.

use anyhow::Result;
use code_code_core::plugin::remote::RemoteProjectInfo;
use code_code_core::plugin::thread_workspace::{LOCAL, checkout_choices_in, ensure_choosable};
use code_code_core::plugin::view::{FieldKind, Form, FormField, FormValues};
use code_code_core::plugin::{ConfiguredThread, PreparedThread, Provisioning, Requester, ThreadChoice, ThreadChoices, ThreadSettings};
use serde_json::json;

use super::SQL_KIND;

/// The folder whose threads choose where they work: the project, or a sandbox.
const CHOOSING: &str = "notes";

/// The choice of a sandbox of a thread's own.
const SANDBOX: &str = "sandbox";

/// The field of a sandbox's settings that names it.
const SANDBOX_NAME: &str = "name";

/// Where a new thread of `project` can work, as code-code's plugins offer it: the
/// project itself, and in a Git repository a worktree of its own; for the folder
/// [`CHOOSING`], a sandbox of its own in place of the worktree, asked its name.
pub(super) async fn thread_choices(project: RemoteProjectInfo) -> Result<ThreadChoices> {
    if project.name != CHOOSING {
        return Ok(tokio::task::spawn_blocking(move || checkout_choices_in(&project.dir)).await?);
    }
    let name = FormField::new(SANDBOX_NAME, "Name", FieldKind::Text).required();
    let form = Form { title: "Sandbox".into(), fields: vec![name], submit: "Start".into(), test: None };
    let sandbox = ThreadChoice { id: SANDBOX.into(), label: "Sandbox".into(), description: "A model of its own, shared with no other thread".into(), form: Some(form), provisioning: Provisioning::NewInstance, unavailable: None };
    Ok(ThreadChoices { choices: vec![ThreadChoice::local("The project itself, shared with the other threads"), sandbox], default: LOCAL.into(), agent_default: None })
}

/// The workspace of a person's new thread of `project`, in the choice `choice`,
/// set up with `values`, as code-code's plugins check and set it up.
pub(super) async fn prepared(project: RemoteProjectInfo, choice: String, values: FormValues) -> Result<PreparedThread> {
    let (path, kind) = (project.path.clone(), project.kind.clone());
    let files = kind != SQL_KIND;
    let choices = thread_choices(project).await?;
    let chosen = choices.choose(Requester::Person, Some(&choice))?;
    ensure_choosable(chosen, &values)?;
    let configured = match chosen.provisioning {
        Provisioning::NewInstance => {
            let name = &values[SANDBOX_NAME];
            ConfiguredThread { settings: Some(ThreadSettings { version: 1, value: json!({ "name": name }).to_string() }), label: Some(format!("Sandbox {name}")) }
        }
        Provisioning::ReuseOriginal | Provisioning::MappedCheckout => ConfiguredThread::default(),
    };
    let pinned = choices.pins(&chosen.id);
    Ok(PreparedThread { project: path, kind, files, choice: chosen.id.clone(), provisioning: chosen.provisioning, configured, pinned })
}
