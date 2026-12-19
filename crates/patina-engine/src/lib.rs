//! The Patina engine.
//!
//! One engine owns the session, the definitions and the hardware (the diagnostic connection
//! to a vehicle, [`diag`], and reading and writing controllers over it, [`flash`]). Front ends are its
//! clients: the desktop app (`patina-gui`, which hosts an engine in its own process), AI
//! clients over MCP ([`mcp`], served over local HTTP by [`http`], or over stdio through
//! [`bridge`]), and the CLI. Scripts can follow a session through the HTTP event stream.
//!
//! Permissions are not decided here: the chat client's permission system decides which MCP
//! tools an AI may call. The tools are laid out so that system has what it needs (see
//! [`tools`]).

pub mod args;
pub mod bridge;
pub mod diag;
pub(crate) mod discover;
pub(crate) mod discover32;
pub mod drive;
pub mod flash;
pub mod host;
pub mod http;
pub mod mcp;
pub mod options;
pub(crate) mod pidmap;
pub mod project;
pub(crate) mod sim_board;
pub(crate) mod sim_session;
pub mod tools;

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use patina_defs::Library;
use patina_session::{Session, Table, from_jsonl, to_jsonl};
use patina_sim::Behaviors;

pub use mcp::Connection;
pub use options::{Args, Journal, Options};

/// Default TCP port of the engine's HTTP server (127.0.0.1 only).
pub const DEFAULT_PORT: u16 = 7878;

/// The session journal's file name in the state folder.
pub const JOURNAL_FILE: &str = "session.jsonl";

pub struct Engine {
    session: Mutex<Session>,
    pub library: Library,
    pub behaviors: Behaviors,
    pub journal: Option<PathBuf>,
    /// Where the engine keeps what outlives a run: flash backups, simulated controllers'
    /// saved state ([`patina_defs::place`]).
    state: PathBuf,
    /// MCP connections by `Mcp-Session-Id`.
    connections: Mutex<HashMap<String, Connection>>,
    /// The diagnostic connection to a vehicle ([`Engine::diagnostics`]).
    diag: diag::DiagState,
    /// Live simulation sessions ([`sim_board`], behind [`sim_session`]).
    pub(crate) sims: sim_session::Sims,
    /// The flash methods ([`Engine::flash`]).
    flash: flash::FlashState,
}

pub(crate) fn system_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A mutex's guard, a poisoned one included: a panic elsewhere leaves the data as it was.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// Start an engine. With a journal, the session resumes from it (if it exists) and every
    /// event is appended to it as it happens. Its state folder is the journal's, else the
    /// active project's ([`patina_defs::place`]).
    pub fn new(library: Library, behaviors: Behaviors, journal: Option<PathBuf>) -> Result<Arc<Self>, String> {
        let state = match journal.as_ref().and_then(|j| j.parent()) {
            Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
            _ => patina_defs::place::active_state_dir(None)?,
        };
        Self::with_state(library, behaviors, journal, state)
    }

    /// Start an engine that keeps its state in `state`.
    pub fn with_state(library: Library, behaviors: Behaviors, journal: Option<PathBuf>, state: PathBuf) -> Result<Arc<Self>, String> {
        // The journal is this engine's alone while it runs: a second engine appending to it
        // (on another port, say) would interleave the two sessions' events.
        let mut file = journal.as_deref().map(open_journal).transpose()?;
        let (session, already_written) = match (&journal, &mut file) {
            (Some(path), Some((file, _))) => {
                let mut text = String::new();
                file.read_to_string(&mut text).map_err(|e| format!("cannot read journal {}: {e}", path.display()))?;
                let events = from_jsonl(&text).map_err(|e| format!("journal {}: {e}", path.display()))?;
                let n = events.len();
                let s = if n == 0 {
                    Session::with_clock(system_ms)
                } else {
                    Session::resume(events, system_ms).map_err(|e| format!("journal {}: {e}", path.display()))?
                };
                (s, n)
            }
            _ => (Session::with_clock(system_ms), 0),
        };
        let engine = Arc::new(Self {
            session: Mutex::new(session),
            library,
            behaviors,
            journal: journal.clone(),
            state,
            connections: Mutex::new(HashMap::new()),
            diag: diag::DiagState::default(),
            sims: sim_session::Sims::default(),
            flash: flash::FlashState::default(),
        });
        if let (Some(path), Some((file, lock))) = (journal, file) {
            engine.start_journal(file, lock, &path, already_written)?;
        }
        Ok(engine)
    }

    /// Append events not yet in the file, then every new event as it happens.
    fn start_journal(&self, mut file: File, lock: File, path: &Path, already_written: usize) -> Result<(), String> {
        // Under the session lock, so no event falls between the backlog and the stream.
        let mut session = self.session();
        let backlog = to_jsonl(&session.events()[already_written..]);
        file.write_all(backlog.as_bytes()).and_then(|()| file.flush()).map_err(|e| format!("cannot write journal {}: {e}", path.display()))?;
        let rx = session.subscribe();
        drop(session);
        let shown = path.display().to_string();
        thread::spawn(move || {
            // Held while the journal is written: the lock ends with the session.
            let _lock = lock;
            for e in rx {
                let line = to_jsonl(std::slice::from_ref(&e));
                if let Err(err) = file.write_all(line.as_bytes()).and_then(|()| file.flush()) {
                    eprintln!("patina engine: journal {shown}: {err}; journaling stopped");
                    return;
                }
            }
        });
        Ok(())
    }

    pub fn session(&self) -> MutexGuard<'_, Session> {
        lock(&self.session)
    }

    /// The state folder: the active project's `.patina/`, or the per-user one.
    pub fn state_dir(&self) -> &Path {
        &self.state
    }

    pub(crate) fn connections(&self) -> MutexGuard<'_, HashMap<String, Connection>> {
        lock(&self.connections)
    }

    /// Load calibration tables from a JSON file (an array of tables). Tables already in the
    /// draft — for example from a resumed journal, possibly edited since — are kept as they
    /// are. Returns (loaded, kept).
    pub fn load_tables_file(&self, path: &Path) -> Result<(usize, usize), String> {
        let text = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let tables: Vec<Table> = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut session = self.session();
        let (mut loaded, mut kept) = (0, 0);
        for t in tables {
            if session.table(&t.id).is_some() {
                kept += 1;
                continue;
            }
            let id = t.id.clone();
            session.load_table(t).map_err(|e| format!("{}: table {id}: {e}", path.display()))?;
            loaded += 1;
        }
        Ok((loaded, kept))
    }
}

/// Open the journal (made if missing) for reading and appending, holding its lock file
/// (`<journal>.lock` beside it) against every other engine until this one ends. The lock is
/// on a file of its own so the journal stays readable while the engine runs (a lock on
/// Windows keeps every other reader out).
fn open_journal(path: &Path) -> Result<(File, File), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock_path = PathBuf::from(lock_path);
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path).map_err(|e| format!("cannot open {}: {e}", lock_path.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(format!(
                "journal {} is in use by another Patina engine (one on another port, with the same project?): connect to that one, or give this one --journal or --no-journal",
                path.display()
            ));
        }
        Err(fs::TryLockError::Error(e)) => return Err(format!("cannot lock {}: {e}", lock_path.display())),
    }
    let file = OpenOptions::new().create(true).read(true).append(true).open(path).map_err(|e| format!("cannot open journal {}: {e}", path.display()))?;
    Ok((file, lock))
}
