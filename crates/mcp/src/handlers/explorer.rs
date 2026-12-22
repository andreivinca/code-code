//! The project's files as the explorer shows them: the tree, its rows' menu
//! entries, and searching the files for text.

use code_code_core::explorer::{self, Node};
use code_code_core::search::SearchOptions;
use code_code_core::workspace::{Command, Reply, Workspace, WorkspaceState as _};
use code_code_core::paths;
use serde_json::{Value, json};

use super::{AGENTS, Target};
use crate::ToolArgs;
use crate::reports;
use crate::tools::defaults;

pub(super) fn list_files(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let workspace = workspace.read();
    let root = workspace.explorer().ok_or_else(|| anyhow::anyhow!("The project's files are not listed yet"))?;
    let top = named(root, args)?;
    Ok(json!({ "tree": node_json(&workspace, top, args.number("depth").unwrap_or(defaults::EXPLORER_DEPTH)) }))
}

/// The row of `root`'s tree a call names by its `row` id or its `path`; `root` when it
/// names none.
fn named<'a>(root: &'a Node, args: &ToolArgs) -> anyhow::Result<&'a Node> {
    if let Some(row) = args.text("row") {
        return find(root, &|node| node.id == row).ok_or_else(|| anyhow::anyhow!("There is no row {row} in the explorer"));
    }
    match args.path("path") {
        Some(path) => {
            find(root, &|node| explorer::path_of(&node.id).is_some_and(|p| paths::same_path(&p, &path)))
                .ok_or_else(|| anyhow::anyhow!("{} is not in the explorer", path.display()))
        }
        None => Ok(root),
    }
}

/// Do what an entry of an explorer row's menu does, as choosing it there does.
pub(super) fn run_explorer_action(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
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
pub(super) async fn search_files(target: &Target, args: &ToolArgs) -> anyhow::Result<Value> {
    let workspace = target.workspace()?;
    let query = args.required_text("query")?.to_string();
    let options = SearchOptions {
        match_case: args.boolean("match_case", false)?,
        whole_word: args.boolean("whole_word", false)?,
        regex: args.boolean("regex", false)?,
    };
    let max = args.count("max_matches").unwrap_or(defaults::SEARCH_MATCHES);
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
    let info = workspace.row_info(&node.id);
    let actions: Vec<String> = info.actions.into_iter().map(|a| a.label).collect();
    let mut row = json!({
        "row": node.id,
        "label": node.label,
        "kind": reports::node_kind_name(explorer::kind_of(&node.id)),
        "path": explorer::path_of(&node.id),
        "actions": actions,
    });
    if !info.projects.is_empty() {
        row["projects"] = json!(info.projects);
    }
    if node.children.is_empty() {
        return row;
    }
    match depth {
        0 => row["children_count"] = json!(node.children.len()),
        _ => row["children"] = node.children.iter().map(|child| node_json(workspace, child, depth - 1)).collect(),
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_named_by_its_id_or_its_path() {
        let file = std::env::temp_dir().join("App.cs");
        let node = |id: String, children| Node { label: id.clone(), id, children };
        let app = node(explorer::project_id("0"), vec![node(explorer::file_id(&file), Vec::new())]);
        let root = node(explorer::ROOT_ID.into(), vec![node(explorer::group_id("/src"), vec![app])]);
        let named = |args: Value| named(&root, &ToolArgs::new(args)).map(|node| node.id.clone());

        assert_eq!(named(json!({})).unwrap(), "root:");
        assert_eq!(named(json!({ "row": "root:" })).unwrap(), "root:");
        assert_eq!(named(json!({ "row": "group:/src" })).unwrap(), "group:/src");
        assert_eq!(named(json!({ "row": "p:0" })).unwrap(), "p:0");
        assert_eq!(named(json!({ "path": file })).unwrap(), explorer::file_id(&file));
        assert_eq!(named(json!({ "row": "p:1" })).unwrap_err().to_string(), "There is no row p:1 in the explorer");
        assert!(named(json!({ "path": "/elsewhere" })).unwrap_err().to_string().contains("is not in the explorer"));
    }
}
