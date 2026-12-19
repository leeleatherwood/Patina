//! Session state: a pure function of the event log.

use std::collections::BTreeMap;

use crate::event::{ClientId, ClientKind, Decision, Event, EventKind, ImageWrite, Place, ProposedEdit, Seq};
use crate::ops::Change;
use crate::table::Table;

#[derive(Debug, Clone, PartialEq)]
pub struct ClientInfo {
    pub kind: ClientKind,
    pub label: String,
    pub connected: bool,
    /// Where the client is looking or working.
    pub focus: Option<Place>,
    /// What it has selected, and when.
    pub selection: Option<(Seq, Place)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChangeRecord {
    pub seq: Seq,
    pub client: ClientId,
    pub change: Change,
    pub rationale: String,
    pub prediction: Option<String>,
    pub proposal: Option<Seq>,
    /// Set when this record undoes another.
    pub reverts: Option<Seq>,
    pub reverted_by: Option<Seq>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalStatus {
    Pending,
    Accepted,
    PartlyAccepted,
    Rejected,
    Withdrawn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub seq: Seq,
    pub client: ClientId,
    pub title: String,
    pub rationale: String,
    pub evidence: Vec<String>,
    pub prediction: Option<String>,
    pub edits: Vec<ProposedEdit>,
    pub status: ProposalStatus,
    pub reason: Option<String>,
    /// Edits applied from it.
    pub applied: Vec<Seq>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStatus {
    Prepared,
    Invalidated,
    Executed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WritePlan {
    pub seq: Seq,
    pub client: ClientId,
    pub target: String,
    pub summary: String,
    pub prediction: String,
    /// The draft's content hash, or for a whole image its SHA-256.
    pub content_hash: String,
    /// Set when the plan writes a whole image through the flash engine.
    pub image: Option<ImageWrite>,
    pub status: WriteStatus,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub seq: Seq,
    pub client: ClientId,
    pub place: Place,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub clients: BTreeMap<ClientId, ClientInfo>,
    pub tables: BTreeMap<String, Table>,
    pub changes: BTreeMap<Seq, ChangeRecord>,
    pub proposals: BTreeMap<Seq, Proposal>,
    pub notes: BTreeMap<Seq, Note>,
    pub writes: BTreeMap<Seq, WritePlan>,
    pub last_seq: Seq,
}

impl State {
    /// Rebuild state from a log. Sequence numbers must run 1, 2, 3, …
    pub fn replay<'a>(events: impl IntoIterator<Item = &'a Event>) -> Result<State, String> {
        let mut s = State::default();
        for e in events {
            if e.seq != s.last_seq + 1 {
                return Err(format!("event {} follows event {}: the log has a gap or is out of order", e.seq, s.last_seq));
            }
            s.apply(e);
        }
        Ok(s)
    }

    /// Apply an event. Events are facts the session already validated, so this cannot fail.
    pub(crate) fn apply(&mut self, e: &Event) {
        self.last_seq = e.seq;
        match &e.kind {
            EventKind::Connected { kind, label } => self.connected(e.client, *kind, label),
            EventKind::Disconnected => self.disconnected(e.client),
            EventKind::TableLoaded { table } => self.table_loaded(table),
            EventKind::Edited { change, rationale, prediction, proposal, .. } => self.edited(e, change, rationale, prediction.as_deref(), *proposal),
            EventKind::Reverted { of, change, rationale } => self.reverted(e, *of, change, rationale),
            EventKind::Proposed { title, rationale, evidence, prediction, edits } => self.proposed(e, title, rationale, evidence, prediction.as_deref(), edits),
            EventKind::Decided { proposal, decision } => self.decided(*proposal, decision),
            EventKind::Withdrawn { proposal } => self.withdrawn(*proposal),
            EventKind::Focused { place } => self.focused(e.client, place),
            EventKind::Selected { place } => self.selected(e, place.as_ref()),
            EventKind::Noted { place, text } => self.noted(e, place, text),
            EventKind::WritePrepared { target, summary, prediction, content_hash, image } => {
                self.write_prepared(e, target, summary, prediction, content_hash, image.as_ref())
            }
            EventKind::WriteInvalidated { plan, reason } => self.write_invalidated(*plan, reason),
            EventKind::WriteExecuted { plan } => self.write_executed(*plan),
            // A record of what was done on a vehicle; the connection itself is the engine's.
            EventKind::Diagnostic { .. } => {}
        }
    }

    /// [`EventKind::Connected`]: the client is known, connected, looking at nothing yet.
    fn connected(&mut self, client: ClientId, kind: ClientKind, label: &str) {
        self.clients.insert(client, ClientInfo { kind, label: label.to_string(), connected: true, focus: None, selection: None });
    }

    /// [`EventKind::Disconnected`]: the client is gone, and its selection with it.
    fn disconnected(&mut self, client: ClientId) {
        if let Some(c) = self.clients.get_mut(&client) {
            c.connected = false;
            c.selection = None;
        }
    }

    /// [`EventKind::TableLoaded`]: the table joins the draft.
    fn table_loaded(&mut self, table: &Table) {
        self.tables.insert(table.id.clone(), table.clone());
    }

    /// [`EventKind::Edited`]: the change written into the draft and recorded, and counted as
    /// applied from its proposal.
    fn edited(&mut self, e: &Event, change: &Change, rationale: &str, prediction: Option<&str>, proposal: Option<Seq>) {
        self.write_change(change);
        self.changes.insert(
            e.seq,
            ChangeRecord {
                seq: e.seq,
                client: e.client,
                change: change.clone(),
                rationale: rationale.to_string(),
                prediction: prediction.map(String::from),
                proposal,
                reverts: None,
                reverted_by: None,
            },
        );
        if let Some(p) = proposal.and_then(|p| self.proposals.get_mut(&p)) {
            p.applied.push(e.seq);
        }
    }

    /// [`EventKind::Reverted`]: the undoing change written and recorded, and the change it
    /// undoes marked.
    fn reverted(&mut self, e: &Event, of: Seq, change: &Change, rationale: &str) {
        self.write_change(change);
        if let Some(r) = self.changes.get_mut(&of) {
            r.reverted_by = Some(e.seq);
        }
        self.changes.insert(
            e.seq,
            ChangeRecord {
                seq: e.seq,
                client: e.client,
                change: change.clone(),
                rationale: rationale.to_string(),
                prediction: None,
                proposal: None,
                reverts: Some(of),
                reverted_by: None,
            },
        );
    }

    /// [`EventKind::Proposed`]: a pending proposal.
    fn proposed(&mut self, e: &Event, title: &str, rationale: &str, evidence: &[String], prediction: Option<&str>, edits: &[ProposedEdit]) {
        self.proposals.insert(
            e.seq,
            Proposal {
                seq: e.seq,
                client: e.client,
                title: title.to_string(),
                rationale: rationale.to_string(),
                evidence: evidence.to_vec(),
                prediction: prediction.map(String::from),
                edits: edits.to_vec(),
                status: ProposalStatus::Pending,
                reason: None,
                applied: Vec::new(),
            },
        );
    }

    /// [`EventKind::Decided`]: the proposal accepted (all its edits, or some) or rejected.
    fn decided(&mut self, proposal: Seq, decision: &Decision) {
        if let Some(p) = self.proposals.get_mut(&proposal) {
            match decision {
                Decision::Accept { edits } if edits.len() == p.edits.len() => {
                    p.status = ProposalStatus::Accepted;
                }
                Decision::Accept { .. } => p.status = ProposalStatus::PartlyAccepted,
                Decision::Reject { reason } => {
                    p.status = ProposalStatus::Rejected;
                    p.reason = Some(reason.clone());
                }
            }
        }
    }

    /// [`EventKind::Withdrawn`]: the proposal withdrawn.
    fn withdrawn(&mut self, proposal: Seq) {
        if let Some(p) = self.proposals.get_mut(&proposal) {
            p.status = ProposalStatus::Withdrawn;
        }
    }

    /// [`EventKind::Focused`]: where the client is looking.
    fn focused(&mut self, client: ClientId, place: &Place) {
        if let Some(c) = self.clients.get_mut(&client) {
            c.focus = Some(place.clone());
        }
    }

    /// [`EventKind::Selected`]: what the client has selected (or nothing), and when.
    fn selected(&mut self, e: &Event, place: Option<&Place>) {
        if let Some(c) = self.clients.get_mut(&e.client) {
            c.selection = place.cloned().map(|p| (e.seq, p));
        }
    }

    /// [`EventKind::Noted`]: a note at a place.
    fn noted(&mut self, e: &Event, place: &Place, text: &str) {
        self.notes.insert(e.seq, Note { seq: e.seq, client: e.client, place: place.clone(), text: text.to_string() });
    }

    /// [`EventKind::WritePrepared`]: a write plan, prepared.
    fn write_prepared(&mut self, e: &Event, target: &str, summary: &str, prediction: &str, content_hash: &str, image: Option<&ImageWrite>) {
        self.writes.insert(
            e.seq,
            WritePlan {
                seq: e.seq,
                client: e.client,
                target: target.to_string(),
                summary: summary.to_string(),
                prediction: prediction.to_string(),
                content_hash: content_hash.to_string(),
                image: image.cloned(),
                status: WriteStatus::Prepared,
                reason: None,
            },
        );
    }

    /// [`EventKind::WriteInvalidated`]: the plan can no longer be executed, and why.
    fn write_invalidated(&mut self, plan: Seq, reason: &str) {
        if let Some(w) = self.writes.get_mut(&plan) {
            w.status = WriteStatus::Invalidated;
            w.reason = Some(reason.to_string());
        }
    }

    /// [`EventKind::WriteExecuted`]: the plan was carried out.
    fn write_executed(&mut self, plan: Seq) {
        if let Some(w) = self.writes.get_mut(&plan) {
            w.status = WriteStatus::Executed;
        }
    }

    fn write_change(&mut self, change: &Change) {
        if let Some(t) = self.tables.get_mut(&change.table) {
            t.write(change.cells, &change.after);
        }
    }

    /// FNV-1a over every table's id, axes and values: identifies the exact draft.
    pub fn content_hash(&self) -> String {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for b in bytes {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        for (id, t) in &self.tables {
            eat(id.as_bytes());
            eat(&[0]);
            for v in t.x.breakpoints.iter().chain(t.y.iter().flat_map(|y| &y.breakpoints)).chain(&t.values) {
                eat(&v.to_bits().to_le_bytes());
            }
            eat(&[0xFF]);
        }
        format!("{h:016x}")
    }

    /// The most recent selection made in a connected GUI: what "this" means when a person
    /// tells their AI "smooth this".
    pub fn human_selection(&self) -> Option<&Place> {
        self.human_selection_by().map(|(_, p)| p)
    }

    /// [`State::human_selection`], with the client that made it.
    pub fn human_selection_by(&self) -> Option<(ClientId, &Place)> {
        self.clients
            .iter()
            .filter(|(_, c)| c.connected && c.kind.is_interactive())
            .filter_map(|(id, c)| c.selection.as_ref().map(|(seq, p)| (*seq, *id, p)))
            .max_by_key(|(seq, _, _)| *seq)
            .map(|(_, id, p)| (id, p))
    }

    pub fn next_client_id(&self) -> ClientId {
        ClientId(self.clients.keys().map(|c| c.0 + 1).max().unwrap_or(0))
    }
}
