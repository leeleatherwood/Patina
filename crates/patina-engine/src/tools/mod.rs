//! The MCP tool catalogue.
//!
//! Permission decisions belong to the chat client (Claude Code permission modes and rules,
//! VS Code tool approval). These tools are laid out so that system works well:
//! - **one tool per kind of risk**: reading, editing the draft, connecting to a vehicle and
//!   writing a controller are never the same tool, so "allow reads, ask before writes" is a
//!   list of tool names;
//! - **honest hints**: each tool's [`Tier`] sets MCP's `readOnlyHint` / `destructiveHint` /
//!   `idempotentHint` (and `openWorldHint: false`);
//! - **the prompt shows what will happen**: `write_controller` carries the whole plan made by
//!   `prepare_write` as its arguments, and the session refuses anything that differs.
//!
//! One file per group of tools: `session` (tables, edits, proposals, definitions, the
//! simulated drive, reading and writing a controller), `image` (image analysis, definitions
//! from images, projects from them), `project` (versions and variants), `diagnostics`.

mod diagnostics;
mod image;
mod project;
mod session;

use crate::Engine;
use patina_session::ClientId;
use serde_json::{Value, json};

/// Risk tier of a tool; sets its MCP annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Reads the session, definitions or a vehicle (OBD requests the controller only answers).
    Observe,
    /// Computes without changing anything (simulation, planning).
    Analyze,
    /// Changes the session's draft or views; never a vehicle.
    Draft,
    /// Connects to a vehicle (an adapter that transmits on its bus) or changes a controller's
    /// diagnostic session; erases and writes nothing. Not read-only, not destructive.
    Vehicle,
    /// Changes or erases what a controller stores (destructive).
    Write,
}

impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Observe => "observe",
            Tier::Analyze => "analyze",
            Tier::Draft => "draft",
            Tier::Vehicle => "vehicle",
            Tier::Write => "write",
        }
    }

    pub(super) fn read_only(self) -> bool {
        matches!(self, Tier::Observe | Tier::Analyze)
    }
}

type Run = fn(&Engine, ClientId, &Value) -> Result<Value, String>;

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub tier: Tier,
    pub description: &'static str,
    pub schema: fn() -> Value,
    pub run: Run,
}

/// Every tool, in the catalogue's order: the session's, image analysis, projects, diagnostics,
/// then the simulation sessions' (`crate::sim_session`).
pub fn all() -> impl Iterator<Item = &'static Tool> {
    session::TOOLS.iter().chain(image::TOOLS).chain(project::TOOLS).chain(diagnostics::TOOLS).chain(crate::sim_session::SIM_TOOLS)
}

/// `tools/list` entries.
pub fn list() -> Vec<Value> {
    all()
        .map(|t| {
            json!({
                "name": t.name,
                "title": t.title,
                "description": t.description,
                "inputSchema": (t.schema)(),
                "annotations": {
                    "title": t.title,
                    "readOnlyHint": t.tier.read_only(),
                    "destructiveHint": t.tier == Tier::Write,
                    "idempotentHint": t.tier.read_only(),
                    "openWorldHint": false,
                },
            })
        })
        .collect()
}

/// Run a tool. `None` if there is no such tool. Failures are tool results with `isError`,
/// so the AI sees why.
pub fn call(engine: &Engine, client: ClientId, name: &str, args: &Value) -> Option<Value> {
    let tool = all().find(|t| t.name == name)?;
    let args = if args.is_null() { &json!({}) } else { args };
    Some(match (tool.run)(engine, client, args) {
        Ok(v) => {
            let text = serde_json::to_string_pretty(&v).unwrap_or_default();
            let mut r = json!({ "content": [{ "type": "text", "text": text }], "isError": false });
            if v.is_object() {
                r["structuredContent"] = v;
            }
            r
        }
        Err(msg) => json!({ "content": [{ "type": "text", "text": msg }], "isError": true }),
    })
}

// ---------------------------------------------------------------- schemas

pub(super) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(super) fn to_json(v: impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}
