//! Opening an engine: project, journal, tables, demo. Shared by `patina engine`, `patina mcp`
//! and the desktop app.

use std::{path::PathBuf, sync::Arc};

use patina_defs::{Library, place};
use patina_vendor::Vendor;

use crate::{Engine, JOURNAL_FILE};

/// The session journal to keep.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Journal {
    /// `session.jsonl` in the state folder (the active project's `.patina/`).
    #[default]
    InState,
    /// This file.
    At(PathBuf),
    /// None: the session lives in memory only.
    Off,
}

/// How to open an engine.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The project to work in (`--project`); `None` finds it ([`place::project`]).
    pub project: Option<PathBuf>,
    /// The session journal.
    pub journal: Journal,
    /// Calibration table files (JSON arrays) to load into the draft.
    pub tables: Vec<PathBuf>,
    /// Load the demo project's `demo-calibration.json` (invented values) first.
    pub demo: bool,
}

/// A program's command-line arguments, read one at a time.
pub struct Args<'a> {
    it: std::slice::Iter<'a, String>,
    len: usize,
}

impl<'a> Args<'a> {
    pub fn new(args: &'a [String]) -> Args<'a> {
        Args { it: args.iter(), len: args.len() }
    }

    /// How many arguments have been read.
    pub fn position(&self) -> usize {
        self.len - self.it.len()
    }

    /// The next argument.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&'a str> {
        self.it.next().map(String::as_str)
    }

    /// The value given after `flag`.
    pub fn value(&mut self, flag: &str) -> Result<&'a str, String> {
        self.next().ok_or_else(|| format!("{flag} needs a value"))
    }

    /// The number given after `flag`.
    pub fn number<T: std::str::FromStr>(&mut self, flag: &str) -> Result<T, String> {
        self.next().and_then(|v| v.parse().ok()).ok_or_else(|| format!("{flag} needs a number"))
    }
}

impl Options {
    /// Take an engine option from an argument list; `Ok(false)` if `a` is not one.
    pub fn take(&mut self, a: &str, args: &mut Args) -> Result<bool, String> {
        match a {
            "--project" => self.project = Some(PathBuf::from(args.value(a)?)),
            "--journal" => self.journal = Journal::At(PathBuf::from(args.value(a)?)),
            "--no-journal" => self.journal = Journal::Off,
            "--tables" => self.tables.push(PathBuf::from(args.value(a)?)),
            "--demo" => self.demo = true,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Open the engine in the active project (a `--project` given becomes the process's,
    /// [`place::choose`]): the library with the project's definitions over it, its state folder.
    /// Registers what `vendors` add (behaviours, enhanced diagnostics, flash methods), loads
    /// tables, and returns the engine and one line per thing loaded.
    pub fn open(self, vendors: &[&dyn Vendor]) -> Result<(Arc<Engine>, Vec<String>), String> {
        if let Some(p) = &self.project {
            place::choose(p)?;
        }
        let lib = Library::load_default().map_err(|e| e.to_string())?;
        let project = place::project(None)?;
        let state = place::state_dir(project.as_deref());
        let journal = match self.journal {
            Journal::InState => Some(state.join(JOURNAL_FILE)),
            Journal::At(p) => Some(p),
            Journal::Off => None,
        };
        let mut tables = self.tables;
        if self.demo {
            let demo = lib.root().parent().unwrap_or(lib.root()).join(place::PROJECTS_DIR).join("demo").join("demo-calibration.json");
            tables.insert(0, demo);
        }
        let engine = Engine::with_state(lib, patina_vendor::behaviors(vendors), journal, state)?;
        for v in vendors {
            if let Some(d) = v.diagnostics() {
                engine.diagnostics().register_vendor(d);
            }
            engine.flash().register(|m| v.flash(m));
        }
        let mut report = Vec::new();
        if let Some(p) = &project {
            let own = engine.library.from_project().len();
            report.push(format!("Project {}: {own} definitions of its own", p.display()));
        }
        for t in &tables {
            let (loaded, kept) = engine.load_tables_file(t)?;
            report.push(format!(
                "Tables from {}: {loaded} loaded{}",
                t.display(),
                if kept > 0 { format!(", {kept} kept as already in the session") } else { String::new() }
            ));
        }
        Ok((engine, report))
    }
}
