//! The session: validates every command, records it as an event, applies it to the state and
//! streams it to subscribers. Nothing changes the state any other way.

use std::{
    error::Error,
    fmt,
    sync::mpsc::{self, Receiver, Sender},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::event::{ClientId, ClientKind, Decision, DiagnosticAction, Event, EventKind, ImageWrite, Place, ProposedEdit, Seq};
use crate::ops::{Change, Op};
use crate::state::{ClientInfo, ProposalStatus, State, WriteStatus};
use crate::table::{Cells, Table};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// No such client, or it has disconnected.
    NoClient(ClientId),
    /// The client may not do this.
    NotPermitted(String),
    /// No such table, change, proposal or request.
    NotFound(String),
    /// The command itself is wrong (bad cells, values outside limits, missing rationale…).
    Invalid(String),
    /// The draft or the item moved on since the command was formed.
    Conflict(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::NoClient(c) => write!(f, "{c} is not connected"),
            SessionError::NotPermitted(m) => write!(f, "not permitted: {m}"),
            SessionError::NotFound(m) => write!(f, "not found: {m}"),
            SessionError::Invalid(m) => write!(f, "invalid: {m}"),
            SessionError::Conflict(m) => write!(f, "conflict: {m}"),
        }
    }
}

impl Error for SessionError {}

pub type Result<T> = std::result::Result<T, SessionError>;

/// An edit command.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub table: String,
    pub cells: Cells,
    pub op: Op,
    pub rationale: String,
    pub prediction: Option<String>,
}

impl Edit {
    pub fn new(table: &str, cells: Cells, op: Op) -> Self {
        Self { table: table.into(), cells, op, rationale: String::new(), prediction: None }
    }

    pub fn because(mut self, rationale: &str) -> Self {
        self.rationale = rationale.into();
        self
    }

    pub fn predicting(mut self, prediction: &str) -> Self {
        self.prediction = Some(prediction.into());
        self
    }
}

/// The fields of a write as the executing tool call carried them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownWrite {
    pub target: String,
    pub summary: String,
    pub prediction: String,
    pub content_hash: String,
    /// For a whole-image write: the controller, method, channel, image and backup shown.
    pub image: Option<ImageWrite>,
}

impl ShownWrite {
    /// The fields of a prepared plan, as the write tool's arguments.
    pub fn of(plan: &crate::state::WritePlan) -> Self {
        Self {
            target: plan.target.clone(),
            summary: plan.summary.clone(),
            prediction: plan.prediction.clone(),
            content_hash: plan.content_hash.clone(),
            image: plan.image.clone(),
        }
    }
}

/// A proposal command.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewProposal {
    pub title: String,
    pub rationale: String,
    pub evidence: Vec<String>,
    pub prediction: Option<String>,
    pub edits: Vec<(String, Cells, Op)>,
}

pub struct Session {
    state: State,
    events: Vec<Event>,
    subscribers: Vec<Sender<Event>>,
    clock: Box<dyn FnMut() -> u64 + Send>,
}

fn system_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self::with_clock(system_ms)
    }

    /// A session with its own clock (tests, replays).
    pub fn with_clock(clock: impl FnMut() -> u64 + Send + 'static) -> Self {
        let mut s = Self { state: State::default(), events: Vec::new(), subscribers: Vec::new(), clock: Box::new(clock) };
        s.emit(ClientId::ENGINE, EventKind::Connected { kind: ClientKind::Engine, label: "engine".into() });
        s
    }

    /// Continue a session from its log. Clients of the earlier run are marked disconnected.
    pub fn resume(events: Vec<Event>, clock: impl FnMut() -> u64 + Send + 'static) -> std::result::Result<Self, String> {
        let state = State::replay(&events)?;
        if !state.clients.contains_key(&ClientId::ENGINE) {
            return Err("the log does not start with the engine connecting".into());
        }
        let mut s = Self { state, events, subscribers: Vec::new(), clock: Box::new(clock) };
        let stale: Vec<ClientId> = s.state.clients.iter().filter(|(id, c)| c.connected && **id != ClientId::ENGINE).map(|(id, _)| *id).collect();
        for id in stale {
            s.emit(id, EventKind::Disconnected);
        }
        Ok(s)
    }

    // ----- reading -----

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Events after `seq` (0 = all).
    pub fn events_since(&self, seq: Seq) -> &[Event] {
        let start = usize::try_from(seq).unwrap_or(usize::MAX).min(self.events.len());
        &self.events[start..]
    }

    pub fn table(&self, id: &str) -> Option<&Table> {
        self.state.tables.get(id)
    }

    /// Every later event, in order, until the receiver is dropped.
    pub fn subscribe(&mut self) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.push(tx);
        rx
    }

    // ----- internals -----

    fn emit(&mut self, client: ClientId, kind: EventKind) -> Seq {
        let e = Event { seq: self.state.last_seq + 1, at_ms: (self.clock)(), client, kind };
        self.state.apply(&e);
        self.subscribers.retain(|s| s.send(e.clone()).is_ok());
        self.events.push(e);
        self.state.last_seq
    }

    fn client(&self, id: ClientId) -> Result<&ClientInfo> {
        self.state.clients.get(&id).filter(|c| c.connected).ok_or(SessionError::NoClient(id))
    }

    fn table_or_err(&self, id: &str) -> Result<&Table> {
        self.state.tables.get(id).ok_or_else(|| SessionError::NotFound(format!("table {id}")))
    }

    /// After the draft changes, any prepared write of the old draft is void.
    fn invalidate_writes(&mut self) {
        let hash = self.state.content_hash();
        let stale: Vec<Seq> = self
            .state
            .writes
            .values()
            .filter(|w| {
                // A whole-image plan is bound to the image's bytes, not to the draft.
                w.status == WriteStatus::Prepared && w.image.is_none() && w.content_hash != hash
            })
            .map(|w| w.seq)
            .collect();
        for plan in stale {
            self.emit(ClientId::ENGINE, EventKind::WriteInvalidated { plan, reason: "the draft changed after the plan was prepared".into() });
        }
    }

    // ----- clients -----

    /// Called by the engine when it accepts a connection; the engine decides the kind.
    pub fn connect(&mut self, kind: ClientKind, label: &str) -> Result<ClientId> {
        if kind == ClientKind::Engine {
            return Err(SessionError::NotPermitted("there is one engine".into()));
        }
        let id = self.state.next_client_id();
        self.emit(id, EventKind::Connected { kind, label: label.into() });
        Ok(id)
    }

    pub fn disconnect(&mut self, client: ClientId) -> Result<()> {
        self.client(client)?;
        if client == ClientId::ENGINE {
            return Err(SessionError::NotPermitted("the engine cannot disconnect".into()));
        }
        self.emit(client, EventKind::Disconnected);
        Ok(())
    }

    // ----- the draft -----

    /// Add a table to the draft (the engine, after reading a ROM or a file).
    pub fn load_table(&mut self, table: Table) -> Result<()> {
        table.validate().map_err(SessionError::Invalid)?;
        if self.state.tables.contains_key(&table.id) {
            return Err(SessionError::Conflict(format!("table {} is already loaded", table.id)));
        }
        self.emit(ClientId::ENGINE, EventKind::TableLoaded { table: Box::new(table) });
        self.invalidate_writes();
        Ok(())
    }

    pub fn edit(&mut self, client: ClientId, edit: Edit) -> Result<Seq> {
        let kind = self.client(client)?.kind;
        if kind.is_automated() && edit.rationale.trim().is_empty() {
            return Err(SessionError::Invalid("AI and script edits must say why (rationale)".into()));
        }
        let table = self.table_or_err(&edit.table)?;
        let change = Change::compute(table, edit.cells, &edit.op).map_err(SessionError::Invalid)?;
        let seq = self.emit(client, EventKind::Edited { op: edit.op, change, rationale: edit.rationale, prediction: edit.prediction, proposal: None });
        self.invalidate_writes();
        Ok(seq)
    }

    /// Undo change `of` (an edit or a revert). Refused if its cells have changed since.
    pub fn revert(&mut self, client: ClientId, of: Seq, rationale: &str) -> Result<Seq> {
        self.client(client)?;
        let rec = self.state.changes.get(&of).ok_or_else(|| SessionError::NotFound(format!("change {of}")))?;
        if let Some(by) = rec.reverted_by {
            return Err(SessionError::Conflict(format!("change {of} was already undone by change {by}")));
        }
        let table = self.table_or_err(&rec.change.table)?;
        let now = table.read(rec.change.cells);
        if now.iter().zip(&rec.change.after).any(|(a, b)| a.to_bits() != b.to_bits()) {
            let later = self
                .state
                .changes
                .values()
                .filter(|r| r.seq > of && r.change.table == rec.change.table && r.change.cells.overlaps(&rec.change.cells))
                .map(|r| r.seq.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(SessionError::Conflict(format!("cells of change {of} were changed since (by change {later}); undo those first")));
        }
        let change = rec.change.inverse();
        let rationale = if rationale.trim().is_empty() { format!("undo of change {of}") } else { rationale.to_string() };
        let seq = self.emit(client, EventKind::Reverted { of, change, rationale });
        self.invalidate_writes();
        Ok(seq)
    }

    /// Undo this client's most recent change that is still in effect (undoing an undo
    /// redoes).
    /// Undo the client's most recent change that is still in effect, stepping back through its
    /// history one change per call (its own undos are skipped; see [`Session::redo`]).
    pub fn undo(&mut self, client: ClientId) -> Result<Seq> {
        self.client(client)?;
        let last = self
            .state
            .changes
            .values()
            .rev()
            .find(|r| r.client == client && r.reverted_by.is_none() && !self.is_undo(r.seq))
            .map(|r| r.seq)
            .ok_or_else(|| SessionError::NotFound("nothing to undo".into()))?;
        self.revert(client, last, "")
    }

    /// Redo the client's most recent undo, if it has made no new change since.
    pub fn redo(&mut self, client: ClientId) -> Result<Seq> {
        self.client(client)?;
        let mut target = None;
        for r in self.state.changes.values().rev().filter(|r| r.client == client) {
            if r.reverts.is_none() {
                break; // a new change ends the redo history
            }
            if r.reverted_by.is_none() && self.is_undo(r.seq) {
                target = Some(r.seq);
                break;
            }
        }
        let undo = target.ok_or_else(|| SessionError::NotFound("nothing to redo".into()))?;
        self.revert(client, undo, "")
    }

    /// An undo reverts a change; a redo reverts an undo (and is itself a change again).
    fn is_undo(&self, seq: Seq) -> bool {
        let mut undo = false;
        let mut at = self.state.changes.get(&seq);
        while let Some(r) = at {
            match r.reverts {
                Some(of) => {
                    undo = !undo;
                    at = self.state.changes.get(&of);
                }
                None => break,
            }
        }
        undo
    }

    // ----- proposals -----

    pub fn propose(&mut self, client: ClientId, p: NewProposal) -> Result<Seq> {
        self.client(client)?;
        if p.title.trim().is_empty() || p.rationale.trim().is_empty() {
            return Err(SessionError::Invalid("a proposal needs a title and a rationale".into()));
        }
        if p.edits.is_empty() {
            return Err(SessionError::Invalid("a proposal needs edits".into()));
        }
        let mut scratch = self.state.tables.clone();
        let mut edits = Vec::new();
        for (i, (table, cells, op)) in p.edits.into_iter().enumerate() {
            let t = scratch.get_mut(&table).ok_or_else(|| SessionError::NotFound(format!("table {table}")))?;
            let preview = Change::compute(t, cells, &op).map_err(|e| SessionError::Invalid(format!("edit {i}: {e}")))?;
            t.write(cells, &preview.after);
            edits.push(ProposedEdit { table, cells, op, preview });
        }
        Ok(self.emit(client, EventKind::Proposed { title: p.title, rationale: p.rationale, evidence: p.evidence, prediction: p.prediction, edits }))
    }

    /// Accept (all or some edits) or reject a proposal. Accepted edits are recomputed against
    /// the current draft and applied together, or not at all. Returns the applied changes.
    pub fn decide(&mut self, client: ClientId, proposal: Seq, decision: Decision) -> Result<Vec<Seq>> {
        self.client(client)?;
        let p = self.state.proposals.get(&proposal).ok_or_else(|| SessionError::NotFound(format!("proposal {proposal}")))?;
        if p.status != ProposalStatus::Pending {
            return Err(SessionError::Conflict(format!("proposal {proposal} is {:?}", p.status)));
        }
        let decision = match decision {
            Decision::Accept { edits } if edits.is_empty() => Decision::Accept { edits: (0..p.edits.len()).collect() },
            Decision::Accept { mut edits } => {
                edits.sort_unstable();
                edits.dedup();
                if let Some(bad) = edits.iter().find(|i| **i >= p.edits.len()) {
                    return Err(SessionError::Invalid(format!("proposal {proposal} has no edit {bad}")));
                }
                Decision::Accept { edits }
            }
            Decision::Reject { reason } => Decision::Reject { reason },
        };

        let mut planned = Vec::new();
        if let Decision::Accept { edits } = &decision {
            let mut scratch = self.state.tables.clone();
            for i in edits {
                let e = &p.edits[*i];
                let t = scratch.get_mut(&e.table).ok_or_else(|| SessionError::Conflict(format!("table {} is gone", e.table)))?;
                let change = Change::compute(t, e.cells, &e.op).map_err(|err| SessionError::Conflict(format!("edit {i} no longer applies: {err}")))?;
                t.write(e.cells, &change.after);
                planned.push((e.op.clone(), change));
            }
        }
        let (title, prediction) = (p.title.clone(), p.prediction.clone());

        self.emit(client, EventKind::Decided { proposal, decision });
        let mut applied = Vec::new();
        for (op, change) in planned {
            applied
                .push(self.emit(client, EventKind::Edited { op, change, rationale: title.clone(), prediction: prediction.clone(), proposal: Some(proposal) }));
        }
        if !applied.is_empty() {
            self.invalidate_writes();
        }
        Ok(applied)
    }

    /// The proposer takes a pending proposal back.
    pub fn withdraw(&mut self, client: ClientId, proposal: Seq) -> Result<()> {
        self.client(client)?;
        let p = self.state.proposals.get(&proposal).ok_or_else(|| SessionError::NotFound(format!("proposal {proposal}")))?;
        if p.client != client {
            return Err(SessionError::NotPermitted("only the proposer can withdraw a proposal".into()));
        }
        if p.status != ProposalStatus::Pending {
            return Err(SessionError::Conflict(format!("proposal {proposal} is {:?}", p.status)));
        }
        self.emit(client, EventKind::Withdrawn { proposal });
        Ok(())
    }

    // ----- views and notes -----

    /// Where this client is looking or working. A GUI shows the AI's focus and can follow it.
    pub fn focus(&mut self, client: ClientId, place: Place) -> Result<()> {
        self.client(client)?;
        self.check_place(&place)?;
        self.emit(client, EventKind::Focused { place });
        Ok(())
    }

    pub fn select(&mut self, client: ClientId, place: Option<Place>) -> Result<()> {
        self.client(client)?;
        if let Some(p) = &place {
            self.check_place(p)?;
        }
        self.emit(client, EventKind::Selected { place });
        Ok(())
    }

    pub fn note(&mut self, client: ClientId, place: Place, text: &str) -> Result<Seq> {
        self.client(client)?;
        self.check_place(&place)?;
        if text.trim().is_empty() {
            return Err(SessionError::Invalid("empty note".into()));
        }
        Ok(self.emit(client, EventKind::Noted { place, text: text.into() }))
    }

    /// Record a diagnostic action on a vehicle (by a connected client, or the engine itself).
    pub fn record_diagnostic(&mut self, client: ClientId, action: DiagnosticAction, channel: &str, detail: &str, ok: bool) -> Result<Seq> {
        if client != ClientId::ENGINE {
            self.client(client)?;
        }
        Ok(self.emit(client, EventKind::Diagnostic { action, channel: channel.into(), detail: detail.into(), ok }))
    }

    fn check_place(&self, place: &Place) -> Result<()> {
        if place.view.trim().is_empty() {
            return Err(SessionError::Invalid("empty view".into()));
        }
        if let Some(id) = place.table_id() {
            let t = self.table_or_err(id)?;
            if let Some(c) = place.cells {
                t.check_cells(c).map_err(SessionError::Invalid)?;
            }
        }
        Ok(())
    }

    // ----- writes -----

    /// Lay out a write of the current draft to `target`. Nothing touches a vehicle here: the
    /// plan is what the MCP write tool will carry, field for field, into the chat client's
    /// permission prompt. A prediction is required; it is what the next log is checked
    /// against.
    pub fn prepare_write(&mut self, client: ClientId, target: &str, summary: &str, prediction: &str) -> Result<Seq> {
        self.client(client)?;
        if prediction.trim().is_empty() {
            return Err(SessionError::Invalid("no write without a prediction of its outcome".into()));
        }
        if target.trim().is_empty() || summary.trim().is_empty() {
            return Err(SessionError::Invalid("a write needs a target and a summary".into()));
        }
        let content_hash = self.state.content_hash();
        Ok(self.emit(
            client,
            EventKind::WritePrepared { target: target.into(), summary: summary.into(), prediction: prediction.into(), content_hash, image: None },
        ))
    }

    /// Lay out writing a whole image (`sha256`, its SHA-256) to a controller through the flash
    /// engine, as [`Session::prepare_write`] does for the draft. The plan is bound to the
    /// image's bytes: the executor hashes what it is about to write and the plan only runs if
    /// it is this. Edits to the draft do not void it.
    pub fn prepare_image_write(&mut self, client: ClientId, target: &str, summary: &str, prediction: &str, sha256: &str, image: ImageWrite) -> Result<Seq> {
        self.client(client)?;
        if prediction.trim().is_empty() {
            return Err(SessionError::Invalid("no write without a prediction of its outcome".into()));
        }
        if target.trim().is_empty() || summary.trim().is_empty() {
            return Err(SessionError::Invalid("a write needs a target and a summary".into()));
        }
        let fields = [&image.controller, &image.method, &image.channel, &image.image, &image.backup];
        if sha256.len() != 64 || fields.iter().any(|f| f.trim().is_empty()) {
            return Err(SessionError::Invalid("an image write needs the image's SHA-256, its controller, method, channel, image and backup".into()));
        }
        Ok(self.emit(
            client,
            EventKind::WritePrepared {
                target: target.into(),
                summary: summary.into(),
                prediction: prediction.into(),
                content_hash: sha256.to_ascii_lowercase(),
                image: Some(image),
            },
        ))
    }

    /// Mark a plan executed (the flash engine, just before writing). `shown` is what the
    /// executing tool call carried, i.e. what the person saw in the permission prompt: it must
    /// match the plan exactly, and the draft must still be the one the plan was made for.
    /// A plan executes once.
    pub fn execute_write(&mut self, plan: Seq, shown: &ShownWrite) -> Result<()> {
        self.check_write(plan, shown)?;
        self.emit(ClientId::ENGINE, EventKind::WriteExecuted { plan });
        Ok(())
    }

    /// Everything [`Session::execute_write`] checks, without executing.
    pub fn check_write(&self, plan: Seq, shown: &ShownWrite) -> Result<()> {
        let w = self.state.writes.get(&plan).ok_or_else(|| SessionError::NotFound(format!("write plan {plan}")))?;
        if w.status != WriteStatus::Prepared {
            return Err(SessionError::Conflict(format!("write plan {plan} is {:?}", w.status)));
        }
        let mismatch = [
            ("target", &w.target, &shown.target),
            ("summary", &w.summary, &shown.summary),
            ("prediction", &w.prediction, &shown.prediction),
            ("content_hash", &w.content_hash, &shown.content_hash),
        ]
        .into_iter()
        .find(|(_, planned, given)| planned != given);
        if let Some((field, planned, given)) = mismatch {
            return Err(SessionError::Conflict(format!("{field} '{given}' does not match write plan {plan} ('{planned}')")));
        }
        match (&w.image, &shown.image) {
            (None, None) => {}
            (Some(p), Some(g)) => {
                let mismatch = [
                    ("controller", &p.controller, &g.controller),
                    ("method", &p.method, &g.method),
                    ("channel", &p.channel, &g.channel),
                    ("image", &p.image, &g.image),
                    ("backup", &p.backup, &g.backup),
                ]
                .into_iter()
                .find(|(_, planned, given)| planned != given);
                if let Some((field, planned, given)) = mismatch {
                    return Err(SessionError::Conflict(format!("{field} '{given}' does not match write plan {plan} ('{planned}')")));
                }
                // Bound to the image's bytes, which the executor checks; not to the draft.
                return Ok(());
            }
            (Some(_), None) => {
                return Err(SessionError::Conflict(format!(
                    "write plan {plan} writes an image: the call must carry its controller, method, channel, image and backup"
                )));
            }
            (None, Some(_)) => {
                return Err(SessionError::Conflict(format!("write plan {plan} writes the draft, not an image")));
            }
        }
        if w.content_hash != self.state.content_hash() {
            return Err(SessionError::Conflict("the draft changed after the plan was prepared".into()));
        }
        Ok(())
    }
}
