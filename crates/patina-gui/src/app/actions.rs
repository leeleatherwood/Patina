//! What the person did, applied: edits, undo and redo, selection, and the project's actions
//! (save, restore, compare, build, variants).

use eframe::egui;
use patina_session::{Edit, Place};

use super::{Action, App, sentence, versions::version_label};
use crate::project;

impl App {
    /// Measure changes against the latest saved version.
    pub(super) fn rebase(&mut self) {
        let Some(p) = &self.project else { return };
        self.model.refresh(&self.engine.session());
        let chosen = self.compare_with.as_ref().and_then(|id| p.versions.iter().find(|v| &v.id == id));
        let (values, label) = match chosen {
            Some(v) => match p.project.tables(Some(&v.id)) {
                Ok(t) => (t.into_iter().map(|t| (t.id, t.values)).collect(), version_label(v)),
                Err(e) => {
                    self.set_status(sentence(&e), true);
                    return;
                }
            },
            None => {
                self.compare_with = None;
                let latest = p.versions.first().map_or(0, |v| v.number);
                (p.saved.clone(), format!("Saved (version {latest})"))
            }
        };
        self.model.set_baseline(&values, &label);
    }

    fn project_action(&mut self, a: Action) -> Result<Option<String>, String> {
        let me = self.me;
        let Some(p) = self.project.as_mut() else {
            return Err("no project is open".into());
        };
        let version = |p: &project::OpenProject, id: &str| p.versions.iter().find(|v| v.id == id).cloned().ok_or("no such version".to_string());
        let msg = match a {
            Action::Save(message) => match p.save(&self.engine, &message)? {
                Some(v) => format!("Saved version {}: {}", v.number, v.summary),
                None => "Nothing to save".into(),
            },
            Action::Restore(id) => {
                let v = version(p, &id)?;
                let n = p.restore(&self.engine, me, &id, &format!("Restore version {} ({})", v.number, v.summary))?;
                if n == 0 {
                    format!("The draft already matches version {}", v.number)
                } else {
                    format!("Restored version {} into the draft: {n} table{} changed; Ctrl+Z undoes", v.number, if n == 1 { "" } else { "s" })
                }
            }
            Action::CompareWith(id) => {
                let label = match &id {
                    Some(id) => version_label(&version(p, id)?),
                    None => "the latest save".into(),
                };
                let changes = match &id {
                    Some(id) => p.changes(&self.engine, Some(id))?,
                    None => p.changes(&self.engine, None)?,
                };
                self.compare_with = id;
                // Show the differences right away in every open table.
                for (_, tab) in self.dock.iter_all_tabs_mut() {
                    if let Some(t) = tab.as_table_mut() {
                        t.compare = true;
                    }
                }
                let cells: usize = changes.iter().map(|c| c.cells).sum();
                if changes.is_empty() {
                    format!("Comparing with {label}: no differences")
                } else {
                    format!(
                        "Comparing with {label}: {cells} cell{} in {} table{} differ",
                        if cells == 1 { "" } else { "s" },
                        changes.len(),
                        if changes.len() == 1 { "" } else { "s" }
                    )
                }
            }
            Action::Build(id) => {
                let v = version(p, &id)?;
                self.builds = Some(p.build(&v));
                return Ok(None);
            }
            Action::SwitchVariant(name) => {
                p.switch_variant(&self.engine, me, &name)?;
                self.compare_with = None;
                format!("Switched to variant {name}")
            }
            Action::NewVariant(name) => {
                p.new_variant(&name)?;
                format!("Started variant {name} from the latest version; saves go to it now")
            }
            _ => return Ok(None),
        };
        self.rebase();
        Ok(Some(msg))
    }

    pub(super) fn apply(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        for a in actions {
            let result: Result<Option<String>, String> = {
                match a {
                    Action::Edit { table, cells, op } => {
                        let text = patina_core::capitalized(&op.to_string());
                        self.engine
                            .session()
                            .edit(self.me, Edit::new(&table, cells, op))
                            .map(|_| Some(format!("{text}: {} cell{}", cells.len(), if cells.len() == 1 { "" } else { "s" })))
                            .map_err(|e| e.to_string())
                    }
                    Action::Undo => self.engine.session().undo(self.me).map(|_| Some("Undone".into())).map_err(|e| e.to_string()),
                    Action::Redo => self.engine.session().redo(self.me).map(|_| Some("Redone".into())).map_err(|e| e.to_string()),
                    Action::Revert(seq) => self.engine.session().revert(self.me, seq, "").map(|_| Some("Change undone".into())).map_err(|e| e.to_string()),
                    Action::Open { table, cells } => {
                        self.open(&table, cells);
                        if let Some(c) = cells {
                            let _ = self.engine.session().select(self.me, Some(Place::table(&table, Some(c))));
                        }
                        Ok(None)
                    }
                    Action::Select { table, cells } => {
                        let place = cells.map(|c| Place::table(&table, Some(c)));
                        let _ = self.engine.session().select(self.me, place);
                        Ok(None)
                    }
                    Action::Copy(text) => {
                        let n = text.split(['\t', '\n']).count();
                        ctx.copy_text(text);
                        Ok(Some(format!("Copied {n} values")))
                    }
                    Action::Error(e) => Err(e),
                    a @ (Action::Save(_)
                    | Action::Restore(_)
                    | Action::CompareWith(_)
                    | Action::Build(_)
                    | Action::SwitchVariant(_)
                    | Action::NewVariant(_)) => self.project_action(a),
                }
            };
            match result {
                Ok(Some(msg)) => self.set_status(msg, false),
                Ok(None) => {}
                Err(e) => self.set_status(sentence(&e), true),
            }
        }
    }
}
