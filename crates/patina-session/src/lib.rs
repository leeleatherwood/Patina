//! The shared session.
//!
//! One engine process owns one session; the GUI, AI clients (over MCP) and scripts are its
//! clients. Every command is validated here and recorded as an [`Event`]; the [`State`] is
//! rebuilt exactly by replaying the log. The GUI draws the event stream, which is how a person
//! watches an AI work, and the log is the lab journal.
//!
//! Rules enforced here, not in front ends:
//! - edits are the same [`Op`]s for everyone; values outside a table's limits are refused;
//! - AI and script edits must carry a rationale;
//! - a write is prepared as a plan with a prediction, bound to the exact draft, voided by any
//!   later change, and executed once — only with the exact fields the executing call carried.
//!
//! Who may do what is *not* decided here: that is the chat client's permission system
//! (Claude Code permission modes, VS Code tool approval), applied to Patina's MCP tools.

pub mod event;
pub mod ops;
pub mod session;
pub mod state;
pub mod table;

pub use event::{ClientId, ClientKind, Decision, DiagnosticAction, Event, EventKind, ImageWrite, Place, ProposedEdit, Seq, from_jsonl, to_jsonl};
pub use ops::{Change, Direction, Op};
pub use session::{Edit, NewProposal, Result, Session, SessionError, ShownWrite};
pub use state::{ChangeRecord, ClientInfo, Note, Proposal, ProposalStatus, State, WritePlan, WriteStatus};
pub use table::{Axis, Cells, Grid, Table};
