//! The little of git a project needs, through gitoxide. Nothing here pushes or fetches.

use std::path::Path;

use gix::{ObjectId, bstr::ByteSlice, refs::transaction::PreviousValue};

/// Who a project's commits (and, where git names no one, its branch changes) are signed by.
const NAME: &str = "Patina";
const EMAIL: &str = "patina@localhost";

/// A gitoxide error as the project reports it.
fn git_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// A commit, as the project shows it.
pub(crate) struct CommitInfo {
    pub id: ObjectId,
    pub message: String,
    pub seconds: i64,
    pub when: String,
}

pub(crate) struct Git {
    pub repo: gix::Repository,
}

impl Git {
    /// A new repository whose first branch is `main`.
    pub fn init(dir: &Path) -> Result<Self, String> {
        gix::init(dir).map_err(git_error)?;
        let head = dir.join(".git").join("HEAD");
        std::fs::write(&head, "ref: refs/heads/main\n").map_err(|err| format!("{}: {err}", head.display()))?;
        Self::open(dir)
    }

    pub fn open(dir: &Path) -> Result<Self, String> {
        use gix::config::tree::gitoxide::Committer;
        let mut repo = gix::open(dir).map_err(git_error)?;
        // Branch and HEAD updates write reflog entries signed by git's configured committer.
        // Where there is none (a fresh build machine), sign them as Patina, as its commits are.
        let mut config = repo.config_snapshot_mut();
        config.set_value(&Committer::NAME_FALLBACK, NAME).map_err(git_error)?;
        config.set_value(&Committer::EMAIL_FALLBACK, EMAIL).map_err(git_error)?;
        config.commit().map_err(git_error)?;
        Ok(Self { repo })
    }

    /// The commit HEAD points at; `None` before the first.
    pub fn head(&self) -> Option<ObjectId> {
        self.repo.head().ok()?.id().map(|i| i.detach())
    }

    /// The branch HEAD is on.
    pub fn branch(&self) -> Option<String> {
        let name = self.repo.head_name().ok()??;
        Some(name.shorten().to_str_lossy().into_owned())
    }

    pub fn branches(&self) -> Result<Vec<String>, String> {
        let refs = self.repo.references().map_err(git_error)?;
        let mut out = Vec::new();
        for r in refs.local_branches().map_err(git_error)? {
            let r = r.map_err(git_error)?;
            out.push(r.name().shorten().to_str_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn signature() -> gix::actor::Signature {
        gix::actor::Signature { name: NAME.into(), email: EMAIL.into(), time: gix::date::Time::now_local_or_utc() }
    }

    fn tree_of(&self, commit: ObjectId) -> Result<ObjectId, String> {
        let c = self.repo.find_commit(commit).map_err(git_error)?;
        Ok(c.tree_id().map_err(git_error)?.detach())
    }

    /// Commit `files` (paths relative to the project, `/`-separated) on top of `reference`'s
    /// commit (HEAD when `None`), keeping every other file. Returns `None` when nothing would
    /// change.
    pub fn commit(&self, reference: Option<&str>, files: &[(String, Vec<u8>)], message: &str, allow_empty: bool) -> Result<Option<ObjectId>, String> {
        let parent = match reference {
            None => self.head(),
            Some(r) => self.repo.try_find_reference(r).map_err(git_error)?.and_then(|mut r| r.peel_to_id().ok().map(|i| i.detach())),
        };
        let base = match parent {
            Some(p) => self.tree_of(p)?,
            None => ObjectId::empty_tree(self.repo.object_hash()),
        };
        let mut editor = self.repo.edit_tree(base).map_err(git_error)?;
        for (path, bytes) in files {
            let blob = self.repo.write_blob(bytes).map_err(git_error)?.detach();
            editor.upsert(path.as_str(), gix::object::tree::EntryKind::Blob, blob).map_err(git_error)?;
        }
        let tree = editor.write().map_err(git_error)?.detach();
        if tree == base && parent.is_some() && !allow_empty {
            return Ok(None);
        }
        let sig = Self::signature();
        let mut buf = gix::date::parse::TimeBuf::default();
        let sig = sig.to_ref(&mut buf);
        let id = self.repo.commit_as(sig, sig, reference.unwrap_or("HEAD"), message, tree, parent).map_err(git_error)?.detach();
        if reference.is_none() {
            self.write_index(tree)?;
        }
        Ok(Some(id))
    }

    /// Make git's index match `tree`, so `git status` in the folder agrees with Patina.
    fn write_index(&self, tree: ObjectId) -> Result<(), String> {
        let mut index = self.repo.index_from_tree(&tree).map_err(git_error)?;
        index.write(Default::default(), Default::default()).map_err(git_error)?;
        Ok(())
    }

    /// The file at `path` in `commit`'s tree.
    pub fn read(&self, commit: ObjectId, path: &str) -> Result<Option<Vec<u8>>, String> {
        let tree = self.repo.find_commit(commit).map_err(git_error)?.tree().map_err(git_error)?;
        let Some(entry) = tree.lookup_entry_by_path(path).map_err(git_error)? else {
            return Ok(None);
        };
        let obj = entry.object().map_err(git_error)?;
        Ok(Some(obj.data.clone()))
    }

    /// The file at `path` on `reference`, if both exist.
    pub fn read_ref(&self, reference: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(mut r) = self.repo.try_find_reference(reference).map_err(git_error)? else {
            return Ok(None);
        };
        let id = r.peel_to_id().map_err(git_error)?.detach();
        self.read(id, path)
    }

    /// Every file in `commit`, with its contents.
    pub fn files(&self, commit: ObjectId) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut out = Vec::new();
        let tree = self.tree_of(commit)?;
        self.walk(tree, "", &mut out)?;
        Ok(out)
    }

    fn walk(&self, tree: ObjectId, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let tree = self.repo.find_tree(tree).map_err(git_error)?;
        for entry in tree.iter() {
            let entry = entry.map_err(git_error)?;
            let name = format!("{prefix}{}", entry.filename().to_str_lossy());
            let id = entry.oid().to_owned();
            if entry.mode().is_tree() {
                self.walk(id, &format!("{name}/"), out)?;
            } else {
                let data = self.repo.find_object(id).map_err(git_error)?.data.clone();
                out.push((name, data));
            }
        }
        Ok(())
    }

    /// The commits from HEAD back to the first, following first parents.
    pub fn log(&self) -> Result<Vec<CommitInfo>, String> {
        let mut out = Vec::new();
        let mut next = self.head();
        while let Some(id) = next {
            let c = self.repo.find_commit(id).map_err(git_error)?;
            let time = c.time().map_err(git_error)?;
            let message = c.message_raw().map_err(git_error)?.to_str_lossy().into_owned();
            out.push(CommitInfo { id, message, seconds: time.seconds, when: time.format_or_unix(gix::date::time::format::ISO8601) });
            next = c.parent_ids().next().map(|p| p.detach());
        }
        Ok(out)
    }

    /// A new branch at HEAD.
    pub fn create_branch(&self, name: &str) -> Result<(), String> {
        let head = self.head().ok_or("nothing saved yet")?;
        self.repo
            .reference(format!("refs/heads/{name}").as_str(), head, PreviousValue::MustNotExist, "variant")
            .map_err(|err| format!("variant '{name}': {err}"))?;
        Ok(())
    }

    /// Point HEAD at branch `name` and make the index match it; returns its files.
    pub fn switch_branch(&self, name: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        use gix::refs::{
            Target,
            transaction::{Change, LogChange, RefEdit, RefLog},
        };
        let full = format!("refs/heads/{name}");
        let mut r = self.repo.find_reference(full.as_str()).map_err(|_| format!("no variant called '{name}'"))?;
        let id = r.peel_to_id().map_err(git_error)?.detach();
        self.repo
            .edit_reference(RefEdit {
                change: Change::Update {
                    log: LogChange { mode: RefLog::AndReference, force_create_reflog: false, message: format!("switch to {name}").into() },
                    expected: PreviousValue::Any,
                    new: Target::Symbolic(full.as_str().try_into().map_err(git_error)?),
                },
                name: "HEAD".try_into().map_err(git_error)?,
                deref: false,
            })
            .map_err(git_error)?;
        self.write_index(self.tree_of(id)?)?;
        self.files(id)
    }

    pub fn resolve(&self, hex: &str) -> Result<ObjectId, String> {
        let id = ObjectId::from_hex(hex.as_bytes()).map_err(|_| format!("'{hex}' is not a version id"))?;
        self.repo.find_commit(id).map_err(|_| format!("no version {hex}"))?;
        Ok(id)
    }
}
