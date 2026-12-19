//! Where Patina works: the active project, and the one folder it keeps its state in.
//!
//! A project is one person's work on one vehicle or controller (`projects/README.md`). The
//! active one is the folder given (`--project`, recorded for the whole process with [`choose`]),
//! else `$PATINA_PROJECT`, else the nearest folder at or above the current directory that holds
//! a `patina.toml` or sits directly in a `projects/` folder beside a definitions directory
//! (Patina's own `projects/`). Its `defs/` is loaded over the library
//! (`Library::load_default`). Everything
//! Patina keeps between runs (the session journal, flash backups, simulated controllers' saved
//! state, captures) goes in that project's `.patina/`; with no project, in a per-user folder.

use std::{
    env,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The project chosen on the command line, for the whole process ([`choose`]).
static CHOSEN: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Make `dir` the active project for this process: what a program does with its `--project`,
/// so that everything in it that loads definitions or keeps state agrees. An error if `dir` is
/// not a folder.
pub fn choose(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("--project names {}, which is not a folder", dir.display()));
    }
    *CHOSEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(dir.to_path_buf());
    Ok(())
}

/// The environment variable naming the active project.
pub const PROJECT_ENV: &str = "PATINA_PROJECT";
/// A project's manifest (a tune project's, `patina-project`).
pub const MANIFEST: &str = "patina.toml";
/// The state folder inside a project.
pub const STATE_DIR: &str = ".patina";
/// The folder that holds projects, beside `defs/`.
pub const PROJECTS_DIR: &str = "projects";
/// The folder in a project that holds its controller images.
pub const IMAGES_DIR: &str = "images";

/// The active project: `given`, else the one [`choose`]n, else `$PATINA_PROJECT`, else the
/// nearest project at or above the current directory. `None` when there is none; an error when
/// a folder named does not exist.
pub fn project(given: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let chosen = CHOSEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let given = given.or(chosen.as_deref());
    let from_env = env::var_os(PROJECT_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
    let cwd = env::current_dir().ok();
    project_from(given, from_env.as_deref(), cwd.as_deref())
}

fn project_from(given: Option<&Path>, from_env: Option<&Path>, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    if let Some((dir, from)) = given.map(|d| (d, "--project")).or(from_env.map(|d| (d, PROJECT_ENV))) {
        return if dir.is_dir() { Ok(Some(dir.to_path_buf())) } else { Err(format!("{from} names {}, which is not a folder", dir.display())) };
    }
    Ok(start.and_then(|s| s.ancestors().find(|d| is_project(d)).map(Path::to_path_buf)))
}

/// Where images are kept: the active project's `images/`, then every project's in the
/// `projects/` folder beside the definitions directory `defs`.
pub fn image_dirs(defs: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = project(None).ok().flatten().map(|p| p.join(IMAGES_DIR)).into_iter().collect();
    if let Some(Ok(entries)) = defs.parent().map(|r| std::fs::read_dir(r.join(PROJECTS_DIR))) {
        let mut all: Vec<PathBuf> = entries.flatten().map(|e| e.path().join(IMAGES_DIR)).collect();
        all.sort();
        out.extend(all);
    }
    out.retain(|d| d.is_dir());
    out.dedup();
    out
}

/// A folder holding a `patina.toml`, or one directly in a `projects/` folder that sits beside
/// a `defs/` folder.
fn is_project(dir: &Path) -> bool {
    if dir.join(MANIFEST).is_file() {
        return true;
    }
    let Some(parent) = dir.parent() else { return false };
    parent.file_name().is_some_and(|n| n == PROJECTS_DIR) && parent.parent().is_some_and(|r| r.join("defs").is_dir())
}

/// Where Patina keeps its state: `<project>/.patina`, or [`user_state_dir`] with no project.
pub fn state_dir(project: Option<&Path>) -> PathBuf {
    match project {
        Some(p) => p.join(STATE_DIR),
        None => user_state_dir(),
    }
}

/// The state folder for work outside any project: `%LOCALAPPDATA%\Patina` on Windows,
/// `~/Library/Application Support/Patina` on macOS, `$XDG_STATE_HOME/patina` (else
/// `~/.local/state/patina`) elsewhere; `.patina` here if none of those can be found.
pub fn user_state_dir() -> PathBuf {
    let var = |k: &str| env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = if cfg!(windows) {
        var("LOCALAPPDATA").map(|d| d.join("Patina"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support").join("Patina"))
    } else {
        var("XDG_STATE_HOME").map(|d| d.join("patina")).or_else(|| var("HOME").map(|h| h.join(".local").join("state").join("patina")))
    };
    dir.unwrap_or_else(|| PathBuf::from(STATE_DIR))
}

/// The active project's state folder: [`project`] then [`state_dir`].
pub fn active_state_dir(given: Option<&Path>) -> Result<PathBuf, String> {
    Ok(state_dir(project(given)?.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!("patina-place-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("defs")).unwrap();
        std::fs::create_dir_all(root.join("projects").join("truck").join("notes")).unwrap();
        std::fs::create_dir_all(root.join("elsewhere").join("tune").join("ecm")).unwrap();
        std::fs::write(root.join("elsewhere").join("tune").join(MANIFEST), "name = \"t\"\n").unwrap();
        root
    }

    #[test]
    fn a_folder_in_projects_or_holding_a_manifest_is_found_from_inside_it() {
        let root = tree("found");
        let truck = root.join("projects").join("truck");
        assert_eq!(project_from(None, None, Some(&truck.join("notes"))).unwrap(), Some(truck.clone()));
        assert_eq!(project_from(None, None, Some(&truck)).unwrap(), Some(truck));
        let tune = root.join("elsewhere").join("tune");
        assert_eq!(project_from(None, None, Some(&tune.join("ecm"))).unwrap(), Some(tune));
        // Patina's root, and projects/ itself, are no project.
        assert_eq!(project_from(None, None, Some(&root)).unwrap(), None);
        assert_eq!(project_from(None, None, Some(&root.join("projects"))).unwrap(), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_named_wins_and_must_exist() {
        let root = tree("named");
        let truck = root.join("projects").join("truck");
        let tune = root.join("elsewhere").join("tune");
        assert_eq!(project_from(Some(&tune), Some(&root), Some(&truck)).unwrap(), Some(tune.clone()), "--project first");
        assert_eq!(project_from(None, Some(&tune), Some(&truck)).unwrap(), Some(tune), "then the environment");
        let e = project_from(None, Some(&root.join("nope")), None).unwrap_err();
        assert!(e.contains(PROJECT_ENV) && e.contains("not a folder"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn state_goes_in_the_project_else_a_folder_of_the_user() {
        assert_eq!(state_dir(Some(Path::new("p"))), Path::new("p").join(".patina"));
        assert!(state_dir(None).is_absolute() || state_dir(None) == Path::new(STATE_DIR));
    }
}
