//! The projects open in code-code: listing, opening, adding from a plugin's form (a SQL
//! server), closing and switching worktrees.

use code_code_core::plugin::remote::CallerChange;
use code_code_core::plugin::view::{FieldKind, FormValues};
use code_code_core::runtime::{self, Model};
use code_code_core::{Ide, git, paths};
use serde_json::{Value, json};

use super::Target;
use crate::ToolArgs;
use crate::reports;
use crate::tools::field_text;
use crate::window;

pub(super) fn list_projects(ide: &Model<Ide>) -> Value {
    reports::projects_json(&ide.read())
}

pub(super) fn get_status(target: &Target) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    Ok(target.editors(&workspace, |w| reports::status_json(w)))
}

pub(super) async fn open_project(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let path = args.required_path("path")?;
    anyhow::ensure!(path.exists(), "No such file or folder: {}", path.display());
    let opened = ide.update(|ide| ide.open_project(path))?;
    window::show_listed(ide, opened.index).await?;
    let ide = ide.read();
    let project = &ide.projects()[opened.index];
    let action = if opened.added {
        "added"
    } else {
        "activated"
    };
    Ok(json!({
        "project": project.name(),
        "path": project.path(),
        "branch": project.detail(),
        "action": action,
        "hint": "Pass this path as `project` to build, start and the other tools.",
    }))
}

/// The kinds of project made from a form (a SQL server), with their forms' fields.
pub(super) fn list_project_forms(ide: &Model<Ide>) -> Value {
    let forms = ide.read().plugins().creation_forms();
    let forms: Vec<Value> = forms
        .into_iter()
        .map(|(kind, form)| {
            let fields: Vec<Value> = form
                .fields
                .iter()
                .map(|field| {
                    let (kind, choices) = match &field.kind {
                        FieldKind::Choice(choices) | FieldKind::Dropdown(choices) => ("choice", choices.iter().map(|(value, label)| json!({ "value": value, "label": label })).collect()),
                        FieldKind::Text => ("text", Vec::new()),
                        FieldKind::Number => ("number", Vec::new()),
                        FieldKind::Password => ("password", Vec::new()),
                        FieldKind::Checkbox => ("checkbox", Vec::new()),
                    };
                    json!({
                        "id": field.id,
                        "label": field.label,
                        "kind": kind,
                        "default": field.value,
                        "placeholder": field.placeholder,
                        "required": field.required,
                        "choices": choices,
                        "shown_when": field.shown_when.as_ref().map(|(other, value)| json!({ other: value })),
                        "advanced": field.advanced,
                    })
                })
                .collect();
            json!({ "kind": kind, "title": form.title, "can_test": form.test.is_some(), "fields": fields })
        })
        .collect();
    json!({ "forms": forms })
}

/// The `values` argument of the form tools: each field's value by its id.
fn form_values(args: &ToolArgs) -> anyhow::Result<FormValues> {
    let values = args.value("values").and_then(Value::as_object).ok_or_else(|| anyhow::anyhow!("`values` is required: the fields' values by their ids"))?;
    Ok(values.iter().map(|(id, value)| (id.clone(), field_text(value).unwrap_or_default())).collect())
}

/// Try the values of a form (connect to a SQL server) without adding the project.
pub(super) async fn test_project_form(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let kind = args.required_text("kind")?;
    let values = form_values(args)?;
    let test = ide.read().test_form(None, kind, &values);
    Ok(json!({ "ok": true, "message": test.await? }))
}

/// Add a project made from a form (a SQL server), and show it.
pub(super) async fn create_project(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let kind = args.required_text("kind")?;
    let values = form_values(args)?;
    let opened = ide.update(|ide| ide.create_local_project(kind, &values))?;
    window::show_listed(ide, opened.index).await?;
    let ide = ide.read();
    let project = &ide.projects()[opened.index];
    Ok(json!({ "project": project.name(), "path": project.path(), "kind": kind, "hint": "Pass this path as `project` to get_tree, run_query and the other tools." }))
}

/// Change a project made from a form (a SQL server): the values given over those it has,
/// then open it again with them.
pub(super) fn edit_project(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let given = form_values(args)?;
    ide.update(|ide| {
        let ix = target.index(ide)?;
        let mut values: FormValues = ide.local_edit_form(ix)?.fields.into_iter().map(|field| (field.id, field.value)).collect();
        values.extend(given);
        ide.edit_local_project(ix, &values)?;
        let project = &ide.projects()[ix];
        Ok(json!({ "project": project.name(), "path": project.path() }))
    })
}

/// The worktrees of the project's repository, each with the project of this machine open in it.
pub(super) async fn list_worktrees(ide: &Model<Ide>, target: &Target) -> anyhow::Result<Value> {
    let dir = {
        let ide = ide.read();
        ide.projects()[target.index(&ide)?].dir().to_path_buf()
    };
    let worktrees = runtime::background(move || {
        let root = git::repo_root(&dir).ok_or_else(|| anyhow::anyhow!("{} is not in a git repository", dir.display()))?;
        anyhow::Ok(git::worktrees(&root))
    })
    .await?;
    let ide = ide.read();
    let worktrees: Vec<_> = worktrees
        .into_iter()
        .map(|w| {
            let open = ide.projects().iter().find(|p| !p.is_remote() && paths::relative_to(p.path(), &w.path).is_some()).map(|p| p.path().to_path_buf());
            json!({
                "path": w.path,
                "branch": w.branch,
                "head": w.head,
                "open_as_project": open,
            })
        })
        .collect();
    Ok(json!({ "worktrees": worktrees }))
}

pub(super) async fn switch_worktree(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let switched = ide.update(|ide| {
        let source = target.index(ide)?;
        let worktree = args.required_path("worktree")?;
        ide.switch_project_worktree(source, &worktree)
    })?;
    window::show_listed(ide, switched.index).await?;
    let ide = ide.read();
    let project = &ide.projects()[switched.index];
    Ok(json!({
        "mode": "replace",
        "changed": switched.changed,
        "reused_existing": switched.reused_existing,
        "previous_path": switched.previous_path,
        "worktree": switched.worktree,
        "project": project.name(),
        "path": project.path(),
        "branch": project.detail(),
        "hint": "Pass path as project in subsequent MCP calls.",
    }))
}

/// Take a project out of the list, as Remove Project on its row does; one with unsaved changes
/// only when the call says to discard them. A remote project closes on its machine too.
pub(super) async fn close_project(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let discard = args.boolean("discard", false)?;
    let (path, closing) = ide.update(|ide| {
        let ix = target.index(ide)?;
        let path = ide.projects()[ix].path().to_path_buf();
        anyhow::Ok((path, ide.close_project(ix, discard)))
    })?;
    closing.await?;
    Ok(json!({ "closed": path, "projects": reports::projects_json(&ide.read()) }))
}

/// Move a project to another place in the list, as dragging its row does.
pub(super) fn move_project(ide: &Model<Ide>, target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let to = args.required_index("to", "index in the list")?;
    ide.update(|ide| {
        let ix = target.index(ide)?;
        let count = ide.projects().len();
        anyhow::ensure!(to < count, "No index {to}; there are {count} projects");
        ide.move_project(ix, to);
        Ok(json!({ "moved": ide.projects()[to].path(), "to": to, "projects": reports::projects_json(ide) }))
    })
}

/// A remote plugin's tool; the machine or projects it finds join the list and show.
pub(super) async fn remote_plugin_tool(kind: &str, name: &str, ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let call = {
        let ide = ide.read();
        let plugin = ide.plugins().remotes().by_kind(kind).ok_or_else(|| anyhow::anyhow!("No remote plugin {kind}"))?;
        plugin.call_agent_tool(name, args.all().clone(), ide.events())
    };
    let reply = call.await?;
    if let Some(found) = reply.found {
        ide.update(|ide| ide.add_found(kind, found))?;
    }
    Ok(reply.value)
}

/// The machines, with how busy this one is, measured for the call.
pub(super) async fn list_machines(ide: &Model<Ide>) -> Value {
    let measuring = ide.read().measure_load();
    let load = measuring.await;
    let mut report = reports::machines_json(&ide.read());
    report["load_here"] = json!(load);
    report
}

pub(super) async fn remove_machine(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let host = args.required_text("host")?;
    let removing = ide.update(|ide| ide.remove_machine(host));
    removing.await?;
    Ok(reports::machines_json(&ide.read()))
}

/// Make this machine a test machine, or no longer one, as the call says.
pub(super) async fn set_test_machine(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    anyhow::ensure!(args.all().get("on").is_some(), "Say with on whether it is a test machine");
    let on = args.boolean("on", false)?;
    let changing = ide.update(|ide| ide.set_test_machine(None, on));
    changing.await?;
    Ok(reports::machines_json(&ide.read()))
}

/// Do what `change` makes of the `parent` the call names.
pub(super) async fn change_callers(ide: &Model<Ide>, args: &ToolArgs, change: fn(String) -> CallerChange) -> anyhow::Result<Value> {
    let parent = args.required_text("parent")?.to_string();
    let changing = ide.update(|ide| ide.change_callers(change(parent)));
    changing.await?;
    Ok(reports::machines_json(&ide.read()))
}
