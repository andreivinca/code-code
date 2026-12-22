//! The arguments several tools share, as their input schemas describe them.

use serde_json::{Value, json};

use super::defaults;

/// The `project` argument most tools take.
pub(super) fn project() -> Value {
    json!({
        "type": "string",
        "description": "Project name, git branch or canonical project path returned by open_project/list_projects. Windows paths accept either slash style, case differences, trailing separators and dot segments. Defaults to the project whose chat you work for, else the project shown in the IDE. \"@lead\" is this machine's Lead, the chat of the left panel (in no project, its agents in the home folder) where the agents leading the work here run, for the chat tools and wait_for_events."
    })
}

/// The `thread` argument of the chat's tools.
pub(super) fn chat_thread() -> Value {
    json!({ "type": "string", "description": "A thread_id from list_chat_threads or send_chat_message. Defaults to the project's thread that changed last." })
}

/// The `model` argument of the chat's tools.
pub(super) fn chat_model() -> Value {
    json!({ "type": "string", "description": "The thread's model: an id of list_chat_models, or \"default\" for the agent's default." })
}

/// The `effort` argument of the chat's tools.
pub(super) fn chat_effort() -> Value {
    json!({ "type": "string", "description": "The thread's reasoning effort: one of the model's efforts in list_chat_models (low, medium, high...), or \"default\" for the model's." })
}

/// The `permission_mode` argument of the chat's tools.
pub(super) fn chat_permission_mode() -> Value {
    json!({
        "type": "string",
        "enum": ["read-only", "ask-all", "accept-edits", "auto", "full-access", "default"],
        "description": "What the thread's agent may do without asking: read-only, ask-all (asks before every tool), accept-edits (edits files without asking), auto, full-access (never asks), or default (the agent's own setting)."
    })
}

/// The `machine` argument of the tools that act on a project.
pub(super) fn machine() -> Value {
    json!({
        "type": "string",
        "description": "Run the call on this machine added to code-code (a host of list_machines), as if called there: `project` then names one of its projects, or \"@lead\" for its Lead. Default: this machine, or the machine of the project `project` names."
    })
}

/// The `options` argument: run menu choices by section.
pub(super) fn run_options() -> Value {
    json!({
        "type": "object",
        "additionalProperties": { "type": "string", "minLength": 1 },
        "description": "Run menu choices by section title, as get_status run.options lists them, e.g. {\"Startup\": \"Api\", \"Configuration\": \"Release\"}. A choice is its id or label; a .NET Startup also takes a runnable project's file path (absolute or relative to the solution). Profile names take precedence over project names. Existing choices only: nothing is created."
    })
}

pub(super) fn terminal() -> Value {
    json!({ "type": ["string", "integer"], "minimum": 0, "description": "A stable tab id from list_terminals/open_terminal, an unambiguous case-insensitive title, or a zero-based terminal index. Debug uses id panel:debug and has no numeric terminal index. IDs last until the tab closes or the app restarts. For reads only, omission uses the selected tab." })
}

pub(super) fn wait(what: &str, default: bool) -> Value {
    json!({ "type": "boolean", "description": format!("Wait until {what} (default {default})."), "default": default })
}

pub(super) fn timeout(default: u64) -> Value {
    json!({ "type": "integer", "description": format!("Seconds to wait at most (default {default})."), "default": default })
}

pub(super) fn debug() -> Value {
    json!({ "type": "boolean", "description": "Run under the debugger, so breakpoints stop the apps (default false).", "default": false })
}

/// The `symbol` argument of the tools that find a declaration by its name.
pub(super) fn symbol_name() -> Value {
    json!({ "type": "string", "minLength": 1, "description": "The declaration's name, after the names of those it is declared in when that tells it apart (`OrderService.PlaceOrder`, `Order::total`). Parameters and generic parameters may be left out; get_file_outline lists the names." })
}

/// The `line` argument that picks one of the declarations a name names.
pub(super) fn symbol_line() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Any 1-based line of the declaration meant, when its name names several (overloads); the innermost one spanning it is taken." })
}

/// The `save` argument of the tools that change a file's text.
pub(super) fn save() -> Value {
    json!({ "type": "boolean", "description": "Save the file (default true); false leaves the change unsaved in its editor tab.", "default": true })
}

/// The `discard` argument of the tools that close what may have unsaved changes.
pub(super) fn discard() -> Value {
    json!({ "type": "boolean", "description": "Close even with unsaved changes, losing them (default false).", "default": false })
}

/// The `severity` argument of the tools that answer with the build report.
pub(super) fn severity() -> Value {
    json!({ "type": "string", "enum": ["all", "error", "warning"], "description": "Which diagnostics to list: all (default), only the errors, or only the warnings. The counts of both stay in `errors` and `warnings`.", "default": "all" })
}

/// The `max_diagnostics` argument of the tools that answer with the build report.
pub(super) fn max_diagnostics() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": format!("Diagnostics to list at most, errors first (default {}); `truncated` says whether some were left out.", defaults::BUILD_DIAGNOSTICS), "default": defaults::BUILD_DIAGNOSTICS })
}

/// The `severity` argument of the tool that answers with the language server's diagnostics.
pub(super) fn live_severity() -> Value {
    json!({ "type": "string", "enum": ["problems", "all", "error", "warning", "information", "hint"], "description": "Which diagnostics to list: problems (default: the errors and the warnings), all, or only those of one severity. The counts of every severity stay in `errors`, `warnings`, `information` and `hints`.", "default": "problems" })
}

/// The `max_diagnostics` argument of the tool that answers with the language server's diagnostics.
pub(super) fn max_live_diagnostics() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": format!("Diagnostics to list at most, the worst first (default {}); `truncated` says whether some were left out.", defaults::LIVE_DIAGNOSTICS), "default": defaults::LIVE_DIAGNOSTICS })
}

/// The `frame` argument of the debugging tools.
pub(super) fn frame() -> Value {
    json!({ "type": "integer", "description": "Call stack frame, 0 being where the app paused (default 0).", "default": 0 })
}

/// The `depth` argument of the debugging tools.
pub(super) fn depth() -> Value {
    json!({ "type": "integer", "description": "Levels of object members to include (default 1).", "default": 1 })
}

/// The `kind` argument of the form tools.
pub(super) fn form_kind() -> Value {
    json!({ "type": "string", "description": "The kind of project, as list_project_forms lists it." })
}

/// The `values` argument of the form tools.
pub(super) fn form_values() -> Value {
    json!({ "type": "object", "description": "Each field's value by its id, e.g. {\"engine\": \"postgres\", \"host\": \"localhost\", \"user\": \"postgres\", \"password\": \"...\"}. A checkbox is true or false." })
}

/// The `item` argument of the tree tools.
pub(super) fn tree_item() -> Value {
    json!({ "type": "string", "description": "A tree item's id, as get_tree returns it." })
}

/// The `context` argument of the query tools.
pub(super) fn query_context() -> Value {
    json!({ "type": "string", "description": "Where the query runs, as list_query_contexts lists the contexts. Defaults to the project's default." })
}

/// The `document` argument of the query tools.
pub(super) fn query_document() -> Value {
    json!({ "type": "string", "description": "An open query's id (doc:3) or title, as open_query and list_query_contexts return them; the title names the first query that has it." })
}

/// The `view` argument of the view tools.
pub(super) fn view() -> Value {
    json!({ "type": "string", "description": "A view's name as list_views returns it: an editor view's title (Customers (edit)), or a bottom panel tab's id (view:3); an editor view's document_id (doc:3) names it even when another has its title." })
}

pub(super) fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}
