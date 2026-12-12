//! The tools agents can call on a .NET solution, as MCP's `tools/list` describes
//! them, and reading their arguments.

use serde_json::{Value, json};

/// The agent tool that writes a startup profile to the solution's `.slnLaunch` file.
pub const CREATE_STARTUP_CONFIGURATION: &str = "create_startup_configuration";

/// The tools, as `tools/list` describes them.
pub fn list() -> Vec<Value> {
    vec![json!({
        "name": CREATE_STARTUP_CONFIGURATION,
        "title": "Create startup configuration",
        "description": "Create a named startup profile for one or more runnable projects of a .NET solution. Saves it in the solution's .slnLaunch file and makes it available in the toolbar immediately. Selects it by default but does not start any apps. Existing profiles are preserved; duplicate names or projects, ambiguous project names and non-startable projects are rejected. Use start to run it; Debug/Release are existing build configurations selected separately.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "minLength": 1, "description": "New startup profile name." },
                "startup_projects": { "type": "array", "minItems": 1, "uniqueItems": true, "items": { "type": "string", "minLength": 1 }, "description": "Runnable project names or project file paths (absolute or relative to the solution), from get_status run.details.project_details." },
                "select": { "type": "boolean", "default": true, "description": "Select this profile as the current startup without running it." },
            },
            "required": ["name", "startup_projects"],
        },
        "annotations": { "destructiveHint": false, "idempotentHint": false, "openWorldHint": false },
    })]
}

/// The arguments of [`CREATE_STARTUP_CONFIGURATION`].
pub struct StartupConfiguration {
    /// The new startup profile's name, without the spaces around it.
    pub name: String,
    /// The projects it starts, by name or path.
    pub projects: Vec<String>,
    /// Whether it becomes the current startup.
    pub select: bool,
}

impl StartupConfiguration {
    /// Read them from the tool call's `args`.
    pub fn parse(args: &Value) -> anyhow::Result<Self> {
        let name = args.get("name").and_then(Value::as_str).filter(|name| !name.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("Give the new startup profile a `name`"))?;
        let projects = args.get("startup_projects").and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("`startup_projects` must be an array of runnable project names or paths"))?;
        let projects: Vec<String> = projects.iter().map(|value| {
            value.as_str().filter(|name| !name.trim().is_empty()).map(str::to_string)
                .ok_or_else(|| anyhow::anyhow!("Every startup project must be a non-empty name or path"))
        }).collect::<anyhow::Result<_>>()?;
        let select = args.get("select").and_then(Value::as_bool).unwrap_or(true);
        Ok(Self { name: name.trim().to_string(), projects, select })
    }
}
