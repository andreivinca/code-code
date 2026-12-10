//! The project's files as the explorer shows them: the tree, its rows' menu
//! entries, and searching the files for text.

use code_code_core::explorer::{self, Node, NodeKind};
use code_code_core::runtime::Model;
use code_code_core::search::SearchOptions;
use code_code_core::workspace::{Command, Reply, Workspace, WorkspaceState as _};
use code_code_core::{Ide, paths};
use serde_json::{Value, json};

use super::{AGENTS, resolve};
use crate::ToolArgs;

/// Levels of the tree `list_files` returns when the call does not say.
const DEFAULT_DEPTH: u64 = 3;
/// Matches `search_files` returns when the call does not say.
const DEFAULT_MAX_MATCHES: u64 = 200;

pub(super) fn list_files(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let workspace = workspace.read();
    let root = workspace.explorer().ok_or_else(|| anyhow::anyhow!("The project's files are not listed yet"))?;
    let top = match args.text("path") {
        Some(_) => {
            let path = args.required_path("path")?;
            find(root, &|node| explorer::path_of(&node.id).is_some_and(|p| paths::same_path(&p, &path)))
                .ok_or_else(|| anyhow::anyhow!("{} is not in the explorer", path.display()))?
        }
        None => root,
    };
    Ok(json!({ "tree": node_json(&workspace, top, args.number("depth").unwrap_or(DEFAULT_DEPTH)) }))
}

/// Do what an entry of an explorer row's menu does, as choosing it there does.
pub(super) fn run_explorer_action(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let row = args.required_text("row")?;
    let label = args.required_text("action")?;
    let actions = workspace.read().row_info(row).actions;
    let Some(action) = actions.iter().find(|a| a.label.eq_ignore_ascii_case(label)) else {
        anyhow::ensure!(!actions.is_empty(), "Row {row} has no actions");
        let offered: Vec<&str> = actions.iter().map(|a| a.label.as_str()).collect();
        anyhow::bail!("Row {row} has no action '{label}'; it has: {}", offered.join(", "));
    };
    workspace.update(|w| w.run_row_command(action.command.clone()))?;
    Ok(json!({ "row": row, "action": action.label, "status": workspace.read().status() }))
}

/// `query` in the project's files, saved text only, as the Search panel finds it.
pub(super) async fn search_files(ide: &Model<Ide>, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = resolve(ide, args)?;
    let query = args.required_text("query")?.to_string();
    let options = SearchOptions {
        match_case: args.boolean("match_case", false)?,
        whole_word: args.boolean("whole_word", false)?,
        regex: args.boolean("regex", false)?,
    };
    let max = args.number("max_matches").unwrap_or(DEFAULT_MAX_MATCHES) as usize;
    let search = workspace.update(|w| w.apply(*AGENTS, Command::Search { query, options }));
    let Reply::Search(results) = search.await? else {
        anyhow::bail!("Searching answered something else");
    };
    let total: usize = results.files.iter().map(|f| f.matches.len()).sum();
    let mut files = Vec::new();
    let mut left = max;
    for file in &results.files {
        if left == 0 {
            break;
        }
        let matches: Vec<Value> =
            file.matches.iter().take(left).map(|m| json!({ "line": m.line, "column": m.column, "text": m.preview })).collect();
        left -= matches.len();
        files.push(json!({ "path": file.path, "matches": matches }));
    }
    Ok(json!({ "files": files, "total_matches": total, "truncated": results.truncated || total > max }))
}

/// The first node of `node`'s tree that `wanted` picks.
fn find<'a>(node: &'a Node, wanted: &dyn Fn(&Node) -> bool) -> Option<&'a Node> {
    if wanted(node) {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, wanted))
}

/// A row and, `depth` levels down, the rows below it.
fn node_json(workspace: &Workspace, node: &Node, depth: u64) -> Value {
    let actions: Vec<String> = workspace.row_info(&node.id).actions.into_iter().map(|a| a.label).collect();
    let mut row = json!({
        "row": node.id,
        "label": node.label,
        "kind": kind_name(explorer::kind_of(&node.id)),
        "path": explorer::path_of(&node.id),
        "actions": actions,
    });
    if node.children.is_empty() {
        return row;
    }
    match depth {
        0 => row["children_count"] = json!(node.children.len()),
        _ => row["children"] = node.children.iter().map(|child| node_json(workspace, child, depth - 1)).collect(),
    }
    row
}

fn kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Root => "root",
        NodeKind::Group => "group",
        NodeKind::Project => "project",
        NodeKind::Folder => "folder",
        NodeKind::File => "file",
    }
}
