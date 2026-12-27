//! Exclusive maintenance and automation leases, plus cooperative interactive
//! writers. All admission and path reservations use the same short mutex.
//! Never hold it across filesystem I/O or while waiting on an async operation.
mod git_command;

use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

static WRITERS: Mutex<Vec<Writer>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
const GIT_BUSY: &str = "A Git change needs exclusive access to this checkout. Wait for it to finish or use a separate worktree.";
const GIT_SHARED: &str = "This Git command needs exclusive access. Wait for the other tasks in this checkout to finish or use a separate worktree.";
const RESERVED: &str = "Another task reserved this file. Nothing was written. Work on other files first, then re-read before editing. Do not bypass this reservation.";

#[derive(Debug)]
pub struct Lease {
    id: u64,
    root: PathBuf,
}

struct Writer {
    id: u64,
    cwd: PathBuf,
    key: PathBuf,
    root: PathBuf,
    exclusive: bool,
    shared: bool,
    shells: usize,
    git_shell: bool,
    // Provider command ID -> observed Git mutation. Native calls use the
    // operation guard instead because they do not emit commandExecution.
    commands: HashMap<String, bool>,
    patches: HashMap<String, Vec<PathBuf>>,
    reads: HashSet<PathBuf>,
    claims: HashMap<PathBuf, PathBuf>,
    edits: Vec<Value>,
}

fn normal(path: &Path) -> PathBuf {
    let clean = PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"));
    if cfg!(windows) {
        PathBuf::from(clean.to_string_lossy().to_lowercase())
    } else {
        clean
    }
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn relative(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

impl Writer {
    fn peers<'a>(&'a self, all: &'a [Writer]) -> impl Iterator<Item = &'a Writer> + Clone {
        all.iter()
            .filter(|other| self.id != other.id && overlaps(&self.key, &other.key))
    }

    fn command_active(&self) -> bool {
        self.shells != 0 || !self.commands.is_empty()
    }

    fn git_active(&self) -> bool {
        self.git_shell || self.commands.values().any(|&mutating| mutating)
    }

    fn path(&self, raw: &str) -> Option<PathBuf> {
        let path = Path::new(raw);
        if raw.is_empty()
            || raw.len() > 8192
            || path.components().any(|c| matches!(c, Component::ParentDir))
        {
            return None;
        }
        let path = if path.is_absolute() {
            PathBuf::from(raw.trim_start_matches(r"\\?\"))
        } else {
            self.cwd.join(path)
        };
        path.starts_with(&self.root).then_some(path)
    }

    // Explicit shell reservations are hints about intended writes. They never
    // expand filesystem permissions and do not require a file to exist yet.
    fn declared_paths(&self, paths: &Value) -> Result<Vec<(PathBuf, PathBuf)>, String> {
        let paths = paths
            .as_array()
            .filter(|p| (1..=16).contains(&p.len()))
            .ok_or("Supply 1 to 16 writePaths.")?;
        paths
            .iter()
            .map(|path| {
                let raw = path
                    .as_str()
                    .ok_or("Expected a workspace-relative write path.")?;
                if raw.len() > 8192
                    || raw.contains([':', '*', '?', '"', '<', '>', '|'])
                    || raw.chars().any(char::is_control)
                    || raw.split(['/', '\\']).any(|part| {
                        part.is_empty()
                            || part.ends_with([' ', '.'])
                            || part.eq_ignore_ascii_case(".git")
                    })
                {
                    return Err("Supply workspace-relative file names in writePaths.".into());
                }
                let file = self.cwd.join(raw.replace('\\', "/"));
                Ok((normal(&file), file))
            })
            .collect()
    }

    fn files(&self) -> Vec<String> {
        let mut files = self
            .claims
            .values()
            .take(16)
            .map(|p| relative(&self.root, p))
            .collect::<Vec<_>>();
        files.sort();
        files
    }
}

pub fn acquire(cwd: &Path) -> Result<Lease, String> {
    reserve(cwd, true)
}

pub fn interactive(cwd: &Path) -> Result<Lease, String> {
    reserve(cwd, false)
}

fn reserve(cwd: &Path, exclusive: bool) -> Result<Lease, String> {
    let resolved = cwd
        .canonicalize()
        .map_err(|_| "This workspace is missing or inaccessible.")?;
    if !resolved.is_dir() {
        return Err("Choose a directory.".into());
    }
    let cwd = PathBuf::from(resolved.to_string_lossy().trim_start_matches(r"\\?\"));
    let root = cwd
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(&cwd)
        .to_owned();
    let key = normal(&root);
    let mut writers = WRITERS
        .lock()
        .map_err(|_| "Workspace reservation unavailable.")?;
    let mut peers = writers
        .iter_mut()
        .filter(|w| overlaps(&w.key, &key))
        .collect::<Vec<_>>();
    if peers.iter().any(|w| exclusive || w.exclusive) {
        return Err(
            "Another task is changing this workspace. Wait for it or choose a separate worktree."
                .into(),
        );
    }
    if peers.iter().any(|w| w.git_active()) {
        return Err(GIT_BUSY.into());
    }
    // Command execution alone says nothing about which files will change.
    // Track overlap for attribution even when the new writer starts mid-command.
    let shared = !peers.is_empty();
    for peer in &mut peers {
        peer.shared = true;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    writers.push(Writer {
        id,
        root,
        cwd,
        key: key.clone(),
        exclusive,
        shared,
        shells: 0,
        git_shell: false,
        commands: HashMap::new(),
        patches: HashMap::new(),
        reads: HashSet::new(),
        claims: HashMap::new(),
        edits: Vec::new(),
    });
    Ok(Lease { id, root: key })
}

impl Lease {
    pub fn overlaps(&self, cwd: &Path) -> bool {
        overlaps(&self.root, &normal(cwd))
    }

    fn inspect<T>(&self, f: impl FnOnce(&Writer, &[Writer]) -> T) -> T {
        let writers = WRITERS.lock().unwrap_or_else(|p| p.into_inner());
        let owner = writers
            .iter()
            .find(|w| w.id == self.id)
            .expect("lease lives until drop");
        f(owner, &writers)
    }

    pub fn claimed_files(&self) -> Vec<String> {
        self.inspect(|owner, _| owner.files())
    }

    pub fn command_active(&self) -> bool {
        self.inspect(|owner, _| owner.command_active())
    }

    pub fn context(&self) -> Option<String> {
        self.inspect(|owner, all| {
            let mut peers = owner.peers(all).peekable();
            peers.peek()?;
            let running = peers.clone().any(Writer::command_active);
            let mut room = 768;
            let paths = peers
                .flat_map(|p| p.claims.values())
                .filter(|file| file.starts_with(&owner.cwd))
                .map(|file| relative(&owner.cwd,file))
                .filter(|path| {
                    if path.len() > room { return false; }
                    room -= path.len();
                    true
                })
                .take(16)
                .collect::<Vec<_>>();
            let mut note = concat!(
                "Zero workspace status at send: another task is using this checkout. ",
                "Respect peer reservations. Prefer zero_read (forEdit for planned writes if available) ",
                "and zero_edit. Declare intended zero_shell writePaths when available. Avoid checkout-wide changes. ",
                "Do not bypass a conflict with other tools."
            ).to_owned();
            if running {
                note.push_str(" A peer command is running. Check current file contents before editing.");
            }
            if !paths.is_empty() {
                note.push_str(&format!(" Reserved paths (data): {}", json!(paths)));
            }
            Some(note)
        })
    }

    pub fn checkpoint(&self, params: &mut Value) {
        let mut all = WRITERS.lock().unwrap_or_else(|p| p.into_inner());
        let owner = all
            .iter_mut()
            .find(|w| w.id == self.id)
            .expect("lease lives until drop");
        // Seal solo turns before handing Git their attribution. A peer cannot
        // start writing between this decision and publication of the snapshot.
        // Already-shared turns always require verified edits.
        if !owner.shared {
            owner.exclusive = true;
        }
        params["shared"] = json!(owner.shared);
        params["edits"] = Value::Array(owner.edits.clone());
    }

    // Provider events are observations. They can inform subsequent edits and
    // approvals but cannot intercept an already executing built-in command.
    pub fn observe(&self, item: &Value, done: bool) {
        let Some(kind @ ("fileChange" | "commandExecution")) = item["type"].as_str() else {
            return;
        };
        let Some(id) = item["id"].as_str() else {
            return;
        };
        let git = !done
            && kind == "commandExecution"
            && item["command"].as_str().is_some_and(git_command::mutates);
        let mut all = WRITERS.lock().unwrap_or_else(|p| p.into_inner());
        let Some(owner) = all.iter_mut().find(|w| w.id == self.id) else {
            return;
        };
        if kind == "commandExecution" {
            if done {
                owner.commands.remove(id);
            } else {
                owner.commands.insert(id.to_owned(), git);
            }
            return;
        }
        let mut paths = Vec::new();
        let mut complete = true;
        for change in item["changes"].as_array().into_iter().flatten() {
            let to = change["kind"]["move_path"]
                .as_str()
                .or_else(|| change["kind"]["movePath"].as_str());
            for raw in std::iter::once(change["path"].as_str().unwrap_or_default()).chain(to) {
                if let Some(file) = owner.path(raw) {
                    let key = normal(&file);
                    owner.claims.insert(key.clone(), file);
                    paths.push(key);
                } else {
                    complete = false;
                }
            }
        }
        if done {
            owner.patches.remove(id);
        } else if complete && !paths.is_empty() {
            owner.patches.insert(id.to_owned(), paths);
        }
    }

    pub fn approval_conflict(&self, method: &str, params: &Value) -> Option<String> {
        // Command and permission requests still go through the normal approval
        // policy. They do not by themselves identify a conflicting file edit.
        let command = method == "item/commandExecution/requestApproval";
        let git = command && params["command"].as_str().is_some_and(git_command::mutates);
        if !command && method != "item/fileChange/requestApproval" {
            return None;
        }
        self.inspect(|owner, all| {
            let mut peers = owner.peers(all).peekable();
            peers.peek()?;
            if peers.clone().any(Writer::git_active) {
                return Some(GIT_BUSY.to_owned());
            }
            if command {
                let observed = params["itemId"]
                    .as_str()
                    .is_some_and(|id| owner.commands.get(id) == Some(&true));
                return (git || observed).then(|| GIT_SHARED.to_owned());
            }
            let Some(paths) = params["itemId"].as_str().and_then(|id| owner.patches.get(id)) else {
                return Some("The patch paths could not be verified in this shared checkout.".into());
            };
            peers.any(|peer| paths.iter().any(|path| peer.claims.contains_key(path)))
                .then(|| "Another task reserved a file in this patch. Wait for it to finish and review the file again.".to_owned())
        })
    }

    // An admitted specialist owns its declared paths before the provider
    // sees the prompt. Use the same checks as other local writers.
    pub fn reserve_outputs(&self, paths: &Value) -> Result<(), String> {
        self.prepare("reserve_outputs", &json!({"writePaths":paths}), true)
            .map(drop)
            .map_err(|err| {
                if err == GIT_BUSY || err.ends_with(RESERVED) {
                    format!("Reservation pending: {err}")
                } else {
                    err
                }
            })
    }

    pub fn prepare(
        &self,
        name: &str,
        args: &Value,
        writable_shell: bool,
    ) -> Result<Operation, String> {
        let git =
            name == "zero_shell" && args["command"].as_str().is_some_and(git_command::mutates);
        let mut all = WRITERS
            .lock()
            .map_err(|_| "Workspace reservation unavailable.")?;
        let index = all
            .iter()
            .position(|w| w.id == self.id)
            .ok_or("Task ended.")?;
        let me = &all[index];
        // An auto-executed provider command can start after both turns were
        // admitted. While a known Git mutation is active, withhold writes
        // without preventing ordinary file reads or searches.
        if (name == "zero_edit"
            || (matches!(name, "zero_shell" | "reserve_outputs") && writable_shell))
            && (me.git_active() || me.peers(&all).any(Writer::git_active))
        {
            return Err(GIT_BUSY.into());
        }
        let mut op = Operation {
            id: self.id,
            edit: None,
            reserve_read: name == "zero_read" && args["forEdit"] == true,
            shell: false,
            git,
        };
        match name {
            "zero_edit" => {
                let file = args["path"]
                    .as_str()
                    .and_then(|p| me.path(p))
                    .ok_or("Invalid workspace file path.")?;
                let key = normal(&file);
                if me.peers(&all).any(|p| p.claims.contains_key(&key)) {
                    return Err(RESERVED.into());
                }
                op.edit = Some((
                    relative(&me.root, &file),
                    args["sha256"].as_str().unwrap_or_default().to_owned(),
                ));
                all[index].claims.insert(key, file);
            }
            "zero_shell" | "reserve_outputs" => {
                if git && me.peers(&all).next().is_some() {
                    return Err(GIT_SHARED.into());
                }
                if git && me.command_active() {
                    return Err(GIT_BUSY.into());
                }
                if let Some(paths) = args.get("writePaths") {
                    if !writable_shell {
                        return Err("A read-only command cannot reserve writePaths.".into());
                    }
                    let claims = me.declared_paths(paths)?;
                    for (key, file) in &claims {
                        if me.peers(&all).any(|peer| peer.claims.contains_key(key)) {
                            return Err(format!("{}: {RESERVED}", relative(&me.cwd, file)));
                        }
                    }
                    all[index].claims.extend(claims);
                }
                if name == "reserve_outputs" {
                    return Ok(op);
                }
                // Arm the guard only after every check passed. Drop re-locks
                // WRITERS, so an early return must never carry an armed guard.
                all[index].shells += 1;
                if git {
                    all[index].git_shell = true;
                }
                op.shell = true;
            }
            _ => {}
        }
        Ok(op)
    }
}

pub struct Operation {
    id: u64,
    edit: Option<(String, String)>,
    reserve_read: bool,
    shell: bool,
    git: bool,
}

impl Operation {
    pub fn complete(&self, value: &mut Value) {
        let mut all = WRITERS.lock().unwrap_or_else(|p| p.into_inner());
        let Some(index) = all.iter().position(|w| w.id == self.id) else {
            return;
        };
        if let Some((path, before)) = &self.edit {
            if value["verified"] == true && value["sha256"].is_string() {
                all[index]
                    .edits
                    .push(json!({"path":path,"before":before,"after":value["sha256"]}));
            }
        }
        if self.shell && all[index].shared && value.is_object() {
            value["workspace"] =
                json!("Shared checkout. Check file versions and peer reservations before editing.");
        }
        let rows = if value.is_array() {
            value.as_array_mut()
        } else {
            value.get_mut("files").and_then(Value::as_array_mut)
        };
        if let Some(rows) = rows {
            for row in rows {
                let owner = &all[index];
                let Some(file) = row["path"].as_str().and_then(|p| owner.path(p)) else {
                    continue;
                };
                let key = normal(&file);
                let busy = owner.peers(&all).any(Writer::command_active);
                let claimed = owner.peers(&all).any(|p| p.claims.contains_key(&key));
                if claimed {
                    row["workspace"] =
                        json!("Reserved by another task. Do not edit until it finishes.");
                } else if busy {
                    row["workspace"] =
                        json!("A peer command is running. Use zero_edit to verify this version.");
                } else if owner.peers(&all).any(|p| p.reads.contains(&key)) {
                    row["workspace"] =
                        json!("Another task has read this file. Use zero_edit for writes.");
                } else if owner.peers(&all).next().is_some() {
                    row["workspace"] = json!("Shared checkout. Use zero_edit for writes.");
                }
                if self.reserve_read {
                    let reserved = !claimed;
                    if reserved {
                        all[index].claims.insert(key.clone(), file);
                    }
                    row["reservedForEdit"] = json!(reserved);
                }
                if all[index].reads.len() < 4096 {
                    all[index].reads.insert(key);
                }
            }
        }
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if self.shell {
            let mut all = WRITERS.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(me) = all.iter_mut().find(|w| w.id == self.id) {
                me.shells -= 1;
                if self.git {
                    me.git_shell = false;
                }
            }
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        WRITERS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|w| w.id != self.id);
    }
}
/// Hold through the final installer handoff. New writers cannot race restart.
pub fn freeze_for_update() -> Result<impl Drop, String> {
    let writers = WRITERS
        .lock()
        .map_err(|_| "Workspace reservation unavailable.")?;
    if !writers.is_empty() {
        return Err("A workspace operation started. Retry after it finishes.".into());
    }
    Ok(writers)
}
pub fn active() -> bool {
    WRITERS.lock().map(|v| !v.is_empty()).unwrap_or(true)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_reservations_are_per_path_and_only_after_successful_reads() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let b = interactive(repo.path()).unwrap();
        let read = |l: &Lease| {
            l.prepare("zero_read", &json!({"forEdit":true}), false)
                .unwrap()
        };
        let mut one = json!([{"path":"first"}]);
        let mut both = json!([{"path":"first"},{"path":"second"}]);
        let a_op = read(&a);
        let b_op = read(&b);
        assert!(a.claimed_files().is_empty() && b.claimed_files().is_empty());
        a_op.complete(&mut one);
        b_op.complete(&mut both);
        assert_eq!(one[0]["reservedForEdit"], true);
        assert_eq!(both[0]["reservedForEdit"], false);
        assert_eq!(both[1]["reservedForEdit"], true);
        assert_eq!(a.claimed_files(), ["first"]);
        assert_eq!(b.claimed_files(), ["second"]);
        assert!(b
            .prepare("zero_edit", &json!({"path":"first"}), false)
            .is_err());
    }

    #[test]
    fn solo_after_snapshot_cannot_race_new_writer() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let mut params = json!({});
        a.checkpoint(&mut params);
        assert_eq!(params["shared"], false);
        assert!(interactive(repo.path()).is_err());
        drop(a);
        assert!(interactive(repo.path()).is_ok());
    }

    #[test]
    fn writers_share_distinct_paths_and_report_only_their_own_verified_edits() {
        let repo = tempfile::tempdir().unwrap();
        std::fs::create_dir(repo.path().join(".git")).unwrap();
        std::fs::create_dir(repo.path().join("src")).unwrap();
        let a = interactive(repo.path()).unwrap();
        let b = interactive(&repo.path().join("src")).unwrap();
        assert!(acquire(repo.path()).is_err());
        let mut first = json!([{"path":"src/a.rs"}]);
        let mut second = json!([{"path":"a.rs"}]);
        a.prepare("zero_read", &Value::Null, false)
            .unwrap()
            .complete(&mut first);
        b.prepare("zero_search", &Value::Null, false)
            .unwrap()
            .complete(&mut second);
        assert!(second[0]["workspace"]
            .as_str()
            .unwrap()
            .contains("has read"));

        let args = json!({"path":"a.rs","sha256":"before"});
        let edit = b.prepare("zero_edit", &args, false).unwrap();
        assert!(a.context().unwrap().contains("src/a.rs"));
        a.prepare("zero_read", &Value::Null, false)
            .unwrap()
            .complete(&mut first);
        assert!(first[0]["workspace"].as_str().unwrap().contains("Reserved"));
        let overlap = json!({"path":"src/a.rs"});
        assert!(a.prepare("zero_edit", &overlap, false).is_err());
        assert!(a
            .prepare("zero_edit", &json!({"path":"src/b.rs"}), false)
            .is_ok());
        edit.complete(&mut json!({"verified":true,"sha256":"after"}));
        drop(edit);
        let mut checkpoint = json!({});
        b.checkpoint(&mut checkpoint);
        assert_eq!(
            checkpoint,
            json!({"shared":true,"edits":[{"path":"src/a.rs","before":"before","after":"after"}]})
        );
        assert!(a.prepare("zero_edit", &overlap, false).is_err());
        drop(b);
        assert!(a.context().is_none());
        assert!(a.prepare("zero_edit", &overlap, false).is_ok());
        a.checkpoint(&mut checkpoint);
        assert_eq!(checkpoint, json!({"shared":true,"edits":[]}));
        assert!(acquire(repo.path()).is_err());
        drop(a);
        assert!(acquire(repo.path()).is_ok());
    }

    #[test]
    fn ordinary_shells_allow_admission_approvals_and_unrelated_edits() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let shell = a.prepare("zero_shell", &Value::Null, true).unwrap();
        assert!(a.command_active());
        let b = interactive(repo.path()).unwrap();
        assert!(b.context().unwrap().contains("peer command"));
        let other = b.prepare("zero_shell", &Value::Null, true).unwrap();
        assert!(b.command_active());
        assert!(acquire(repo.path()).is_err());
        assert!(b
            .approval_conflict(
                "item/commandExecution/requestApproval",
                &json!({"command":"cargo check"})
            )
            .is_none());
        assert!(b
            .approval_conflict(
                "item/permissions/requestApproval",
                &json!({"permissions":{"network":{"enabled":true}}})
            )
            .is_none());
        let mut rows = json!([{"path":"file"}]);
        b.prepare("zero_read", &json!({"forEdit":true}), false)
            .unwrap()
            .complete(&mut rows);
        assert_eq!(rows[0]["reservedForEdit"], true);
        assert!(rows[0]["workspace"]
            .as_str()
            .unwrap()
            .contains("peer command"));
        assert!(b
            .prepare("zero_edit", &json!({"path":"file"}), false)
            .is_ok());
        assert!(a
            .prepare("zero_edit", &json!({"path":"file"}), false)
            .is_err());
        let mut output = json!({"exitCode":0});
        shell.complete(&mut output);
        assert!(output["workspace"]
            .as_str()
            .unwrap()
            .contains("Shared checkout"));
        drop(shell);
        assert!(!a.command_active());
        drop(other);
        assert!(!b.command_active());
    }

    #[test]
    fn lifetime_tracks_multiple_native_and_provider_commands_without_locking_the_checkout() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let command = json!({"type":"commandExecution","id":"cmd"});
        a.observe(&command, false);
        let b = interactive(repo.path()).unwrap();
        let first = a.prepare("zero_shell", &Value::Null, false).unwrap();
        let second = a.prepare("zero_shell", &Value::Null, true).unwrap();
        drop(second);
        a.observe(&command, true);
        assert!(a.command_active());
        drop(first);
        assert!(!a.command_active());
        a.observe(&command, false);
        assert!(a.command_active());
        assert!(b
            .prepare("zero_edit", &json!({"path":"file"}), false)
            .is_ok());
        b.observe(
            &json!({"type":"fileChange","id":"patch","changes":[{"path":"unrelated"}]}),
            false,
        );
        assert!(b
            .approval_conflict(
                "item/fileChange/requestApproval",
                &json!({"itemId":"patch"})
            )
            .is_none());
        a.observe(&command, true);
        assert!(!a.command_active());
    }

    #[test]
    fn declared_shell_writes_reserve_all_paths_or_none_until_turn_end() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let b = interactive(repo.path()).unwrap();
        let prepare = |writer: &Lease, paths: Value| {
            writer.prepare("zero_shell", &json!({"writePaths":paths}), true)
        };
        let cmd = prepare(&a, json!(["src/one.rs", "src/two.rs"])).unwrap();
        assert!(b
            .prepare(
                "zero_shell",
                &json!({"command":"git reset --hard", "writePaths":["other"]}),
                true
            )
            .is_err());
        assert!(prepare(&b, json!(["other", r"src\two.rs"])).is_err());
        assert!(b.claimed_files().is_empty());
        assert!(!b.command_active());
        assert!(prepare(&b, json!(["other"])).is_ok());
        assert!(b
            .prepare("zero_edit", &json!({"path":"src/one.rs"}), false)
            .is_err());
        assert!(prepare(&a, json!(["other"])).is_err());
        drop(cmd);
        assert!(!a.command_active());
        assert!(prepare(&b, json!(["src/two.rs"])).is_err());
        drop(a);
        assert!(prepare(&b, json!(["src/two.rs"])).is_ok());
    }

    #[test]
    fn observed_git_mutation_pauses_peer_writes_until_completion() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let b = interactive(repo.path()).unwrap();
        let item = json!({"type":"commandExecution","id":"cmd","command":"git checkout main"});
        let command = json!({"command":"Set-Content file test", "writePaths":["file"]});
        let edit = json!({"path":"other"});
        a.observe(&item, false);
        assert!(b.prepare("zero_shell", &command, true).is_err());
        assert!(b.prepare("zero_edit", &edit, false).is_err());
        assert!(b.claimed_files().is_empty());
        assert!(b.prepare("zero_read", &Value::Null, false).is_ok());
        assert!(b
            .approval_conflict("item/commandExecution/requestApproval", &command)
            .is_some());
        a.observe(&item, true);
        assert!(b
            .approval_conflict("item/commandExecution/requestApproval", &command)
            .is_none());
        assert!(b.prepare("zero_shell", &command, true).is_ok());
        assert!(b.prepare("zero_edit", &edit, false).is_ok());
    }

    #[test]
    fn invalid_shell_reservations_leave_no_claims() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        for paths in [
            json!([]),
            json!([""]),
            json!([".."]),
            json!(["../a"]),
            json!(["/abc"]),
            json!(["D:/abc"]),
            json!(["abc/.git/index"]),
            json!(["ok", false]),
            json!(["x*"]),
            json!(vec!["file"; 17]),
        ] {
            assert!(a
                .prepare("zero_shell", &json!({"writePaths":paths}), true)
                .is_err());
        }
        assert!(a
            .prepare("zero_shell", &json!({"writePaths":["file"]}), false)
            .is_err());
        assert!(a.claimed_files().is_empty());
        assert!(!a.command_active());
    }

    #[test]
    fn git_changes_still_need_exclusive_access() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let git = json!({"command":"git reset --hard"});
        let changing = a.prepare("zero_shell", &git, true).unwrap();
        assert!(interactive(repo.path()).is_err());
        drop(changing);
        let b = interactive(repo.path()).unwrap();
        assert!(a.prepare("zero_shell", &git, true).is_err());
        assert!(a
            .approval_conflict("item/commandExecution/requestApproval", &git)
            .is_some());
        assert!(a
            .prepare("zero_shell", &json!({"command":"git status"}), true)
            .is_ok());
        drop(b);
        let item = json!({"type":"commandExecution","id":"cmd","command":"git reset --hard"});
        a.observe(&item, false);
        assert!(interactive(repo.path()).is_err());
        a.observe(&item, true);
        assert!(interactive(repo.path()).is_ok());
    }

    #[test]
    fn pending_patches_cover_renames_and_recheck_peer_claims() {
        let repo = tempfile::tempdir().unwrap();
        let a = interactive(repo.path()).unwrap();
        let b = interactive(repo.path()).unwrap();
        let approval = "item/fileChange/requestApproval";
        let params = json!({"itemId":"patch"});
        assert!(a.approval_conflict(approval, &params).is_some());
        let patch = json!({"id":"patch","type":"fileChange","changes":[{"path":"old","kind":{"movePath":"new"}}]});
        a.observe(&patch, false);
        assert!(a.approval_conflict(approval, &params).is_none());
        assert_eq!(a.claimed_files(), ["new", "old"]);
        assert!(b
            .prepare("zero_edit", &json!({"path":"new"}), false)
            .is_err());
        b.observe(
            &json!({"type":"fileChange","id":"conflict","changes":[{"path":"new"}]}),
            false,
        );
        assert!(a.approval_conflict(approval, &params).is_some());
        assert!(b
            .approval_conflict(approval, &json!({"itemId":"conflict"}))
            .is_some());
    }

    #[test]
    fn overlapping_checkouts_share_one_writer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        for folder in [".git", "a", "b"] {
            std::fs::create_dir(path.join(folder)).unwrap();
        }
        let lock = acquire(&path.join("a")).unwrap();
        assert!(lock.overlaps(&path.join("b")));
        assert!(lock.overlaps(path));
        assert!(acquire(&path.join("b")).is_err());
        let other = tempfile::tempdir().unwrap();
        assert!(!lock.overlaps(other.path()));
        let _independent = acquire(other.path()).unwrap();
        drop(lock);
        assert!(acquire(&path.join("b")).is_ok());
    }
}
