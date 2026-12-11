//! Reading a paused program: the variables of a frame, their members, and
//! expressions evaluated in a frame.

use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use serde_json::json;

use super::client::DapClient;
use super::types::{Scope, Variable};

/// Members listed per variable when walking a tree; the rest are counted, not shown.
const MAX_MEMBERS: usize = 50;

/// A value read from a paused program, with its members as far down as asked.
#[derive(Debug, Clone, Serialize)]
pub struct Inspected {
    /// The variable's name; an evaluated expression has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub value: String,
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    /// Whether a variable has members, read or not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expandable: bool,
    /// How many members were left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more_members: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<Inspected>>,
}

/// The variables of every scope of a frame (netcoredbg has one: Locals).
pub async fn frame_variables(client: &DapClient, frame_id: i64, skipped: &[String]) -> anyhow::Result<Vec<Variable>> {
    let body = client.request("scopes", json!({ "frameId": frame_id })).await?;
    let scopes: Vec<Scope> = serde_json::from_value(body["scopes"].clone())?;
    let mut all = Vec::new();
    for scope in scopes.iter().filter(|s| s.variables_reference != 0 && !skipped.contains(&s.name)) {
        all.extend(variables(client, scope.variables_reference).await?);
    }
    Ok(all)
}

/// The members of a variable (or the variables of a scope).
pub async fn variables(client: &DapClient, reference: i64) -> anyhow::Result<Vec<Variable>> {
    let body = client.request("variables", json!({ "variablesReference": reference })).await?;
    Ok(serde_json::from_value(body["variables"].clone())?)
}

/// `variables` with their members `depth` levels down.
pub fn inspect_variables<'a>(client: &'a DapClient, variables: Vec<Variable>, depth: usize) -> Pin<Box<dyn Future<Output = Vec<Inspected>> + 'a>> {
    Box::pin(async move {
        let mut out = Vec::new();
        for variable in variables {
            let mut entry = Inspected {
                name: Some(variable.name),
                value: variable.value,
                type_name: variable.type_name,
                expandable: variable.variables_reference != 0,
                more_members: None,
                members: None,
            };
            if variable.variables_reference != 0 && depth > 0 {
                let members = self::variables(client, variable.variables_reference).await.unwrap_or_default();
                if members.len() > MAX_MEMBERS {
                    entry.more_members = Some(members.len() - MAX_MEMBERS);
                }
                let shown = members.into_iter().take(MAX_MEMBERS).collect();
                entry.members = Some(inspect_variables(client, shown, depth - 1).await);
            }
            out.push(entry);
        }
        out
    })
}

/// Evaluate `expression` in a frame, with the members of its result `depth` levels down.
pub async fn evaluate(client: &DapClient, frame_id: i64, expression: &str, depth: usize) -> anyhow::Result<Inspected> {
    let result = evaluate_in(client, frame_id, expression, "repl").await?;
    let mut inspected = Inspected { name: None, value: result.value, type_name: result.type_name, expandable: false, more_members: None, members: None };
    if result.variables_reference != 0 && depth > 0 {
        let members = variables(client, result.variables_reference).await.unwrap_or_default().into_iter().take(MAX_MEMBERS).collect();
        inspected.members = Some(inspect_variables(client, members, depth - 1).await);
    }
    Ok(inspected)
}

/// Evaluate a watch expression in a frame, as a variable named after the expression.
pub async fn evaluate_variable(client: &DapClient, frame_id: i64, expression: &str) -> anyhow::Result<Variable> {
    evaluate_in(client, frame_id, expression, "watch").await
}

/// Evaluate `expression` in a frame for `context` (DAP's `repl`, `watch`, ...).
async fn evaluate_in(client: &DapClient, frame_id: i64, expression: &str, context: &str) -> anyhow::Result<Variable> {
    let body = client.request("evaluate", json!({ "expression": expression, "frameId": frame_id, "context": context })).await?;
    Ok(Variable {
        name: expression.to_string(),
        value: body["result"].as_str().unwrap_or_default().to_string(),
        type_name: body["type"].as_str().map(str::to_string),
        variables_reference: body["variablesReference"].as_i64().unwrap_or(0),
    })
}
