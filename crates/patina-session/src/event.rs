//! Events: the session's only source of truth. State is rebuilt by replaying them.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ops::{Change, Op};
use crate::table::{Cells, Table};

/// Event sequence number, from 1. The id of anything an event creates (a change, a
/// proposal, a note, a write plan) is the sequence number of that event.
pub type Seq = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClientId(pub u32);

impl ClientId {
    /// The engine itself (loading tables, consuming approvals).
    pub const ENGINE: ClientId = ClientId(0);
}

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "client {}", self.0)
    }
}

/// What kind of front end a client is. Set by the engine when it accepts the connection,
/// never claimed by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Engine,
    /// An interactive GUI window with a person in front of it.
    Gui,
    /// An AI over MCP.
    Ai,
    /// The CLI or any other program. Treated like an AI: an AI with a shell can run it.
    Script,
}

impl ClientKind {
    /// A GUI window with a person at it: its selection is what "this" means in the chat.
    pub fn is_interactive(self) -> bool {
        matches!(self, ClientKind::Gui)
    }

    pub fn is_automated(self) -> bool {
        matches!(self, ClientKind::Ai | ClientKind::Script)
    }
}

/// Where something is: a view (`table:spark_main`, `log:drive-3`, …) and optionally cells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cells: Option<Cells>,
}

impl Place {
    pub fn view(view: &str) -> Self {
        Self { view: view.into(), cells: None }
    }

    pub fn table(id: &str, cells: Option<Cells>) -> Self {
        Self { view: format!("table:{id}"), cells }
    }

    /// The table id, if this place is a table.
    pub fn table_id(&self) -> Option<&str> {
        self.view.strip_prefix("table:")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case", deny_unknown_fields)]
pub enum Decision {
    /// Accept these edits (indices into the proposal); empty means all.
    Accept {
        edits: Vec<usize>,
    },
    Reject {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposedEdit {
    pub table: String,
    pub cells: Cells,
    pub op: Op,
    /// What the edit would do to the draft as it was when proposed.
    pub preview: Change,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: Seq,
    /// Wall-clock milliseconds since the Unix epoch.
    pub at_ms: u64,
    pub client: ClientId,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    Connected {
        kind: ClientKind,
        label: String,
    },
    Disconnected,
    TableLoaded {
        table: Box<Table>,
    },
    Edited {
        op: Op,
        change: Change,
        rationale: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prediction: Option<String>,
        /// Set when the edit came from an accepted proposal.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proposal: Option<Seq>,
    },
    Reverted {
        of: Seq,
        change: Change,
        rationale: String,
    },
    Proposed {
        title: String,
        rationale: String,
        evidence: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prediction: Option<String>,
        edits: Vec<ProposedEdit>,
    },
    Decided {
        proposal: Seq,
        decision: Decision,
    },
    Withdrawn {
        proposal: Seq,
    },
    Focused {
        place: Place,
    },
    Selected {
        place: Option<Place>,
    },
    Noted {
        place: Place,
        text: String,
    },
    /// A write of the current draft, laid out for whoever executes it (the MCP write tool
    /// shows these fields in the chat client's permission prompt).
    WritePrepared {
        target: String,
        summary: String,
        prediction: String,
        /// Hash of what the plan writes (hex, so JavaScript reads it exactly): the draft's
        /// content hash, or for a whole image the image's SHA-256.
        content_hash: String,
        /// Set when the plan writes a whole image through the flash engine: which controller,
        /// how, over which connection, and where the backup goes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<ImageWrite>,
    },
    WriteInvalidated {
        plan: Seq,
        reason: String,
    },
    WriteExecuted {
        plan: Seq,
    },
    /// Something done over the engine's diagnostic connection to a vehicle that changes the
    /// connection or the controller: connecting, a vendor's enhanced session, clearing trouble
    /// codes. Reads are not logged. Replaying the log never reconnects anything: the
    /// connection lives in the engine, not in the session state.
    Diagnostic {
        action: DiagnosticAction,
        /// The channel URI, exactly as opened.
        channel: String,
        /// What happened, e.g. the codes cleared or why it was refused.
        detail: String,
        /// Whether it succeeded.
        ok: bool,
    },
}

/// A write of a whole image to a controller through the flash engine, as the plan lays it out
/// and the permission prompt shows it. The image's SHA-256 is the plan's `content_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageWrite {
    /// The controller definition (`defs/`) whose `[flash]` the write follows.
    pub controller: String,
    /// The flash method, by name (`nissan-ncs-can`).
    pub method: String,
    /// The diagnostic connection's channel URI, exactly as opened.
    pub channel: String,
    /// Where the image comes from: a file path, or a project version.
    pub image: String,
    /// Where the backup read from the controller is stored before anything is erased.
    pub backup: String,
}

/// What a [`EventKind::Diagnostic`] event did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticAction {
    Connect,
    Disconnect,
    OpenEnhancedSession,
    CloseEnhancedSession,
    ClearCodes,
    /// Read a controller's whole image through its flash method.
    ReadController,
    /// Read a few bytes of a controller's memory through a flash method.
    ReadMemory,
    /// Wrote an image to a controller through its flash method (or tried to).
    WriteController,
}

impl DiagnosticAction {
    /// In words, for activity lists.
    pub fn describe(self) -> &'static str {
        match self {
            DiagnosticAction::Connect => "connected",
            DiagnosticAction::Disconnect => "disconnected",
            DiagnosticAction::OpenEnhancedSession => "opened the enhanced session",
            DiagnosticAction::CloseEnhancedSession => "closed the enhanced session",
            DiagnosticAction::ClearCodes => "cleared trouble codes",
            DiagnosticAction::ReadController => "read the controller's image",
            DiagnosticAction::ReadMemory => "read a controller's memory",
            DiagnosticAction::WriteController => "wrote an image to the controller",
        }
    }
}

/// The log as JSON Lines, one event per line.
pub fn to_jsonl(events: &[Event]) -> String {
    let mut out = String::new();
    for e in events {
        out.push_str(&serde_json::to_string(e).expect("events always serialize"));
        out.push('\n');
    }
    out
}

pub fn from_jsonl(text: &str) -> Result<Vec<Event>, String> {
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(i, l)| serde_json::from_str(l).map_err(|e| format!("line {}: {e}", i + 1))).collect()
}
