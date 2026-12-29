use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};
use tauri::Emitter;

mod checkpoints;
mod delivery;
mod favicon;
mod files;
mod native;
mod revisions;
#[cfg(test)]
mod tests;

const MAX_FILE: usize = 1024 * 1024;
const MAX_OUTPUT: usize = 8 * 1024 * 1024;
const GAP: &str = "The checkout changed. Refresh and review again.";
type Paths = BTreeSet<String>;

fn hash(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn field<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .with_context(|| format!("Missing {key}"))
}

pub(crate) fn workspace_item(payload: &Value) -> Result<PathBuf> {
    let root = canonical(Path::new(field(payload, "cwd")?))?;
    files::resolve(&root, field(payload, "path")?)
}

fn canonical(path: &Path) -> Result<PathBuf> {
    let path = path
        .canonicalize()
        .context("Workspace or file missing. Refresh or choose its new location.")?;
    #[cfg(windows)]
    if let Some(drive) = path
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .filter(|s| s.as_bytes().get(1) == Some(&b':'))
    {
        return Ok(PathBuf::from(drive));
    }
    Ok(path)
}

fn program(exe: &str, root: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(root)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("LC_ALL", "C");
    for key in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_OBJECT_DIRECTORY",
    ] {
        cmd.env_remove(key);
    }
    cmd
}

fn drain(mut pipe: impl Read, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![];
    pipe.by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    std::io::copy(&mut pipe, &mut std::io::sink())?;
    Ok(bytes)
}

fn run(root: &Path, exe: &str, args: &[&str], allow_difference: bool) -> Result<String> {
    Ok(run_output(root, exe, args, allow_difference, false)?.0)
}

fn run_output(
    root: &Path,
    exe: &str,
    args: &[&str],
    allow_difference: bool,
    trace_setup: bool,
) -> Result<(String, Vec<u8>)> {
    let mut command = program(exe, root);
    if trace_setup {
        command.env("GIT_TRACE_SETUP", "1");
    }
    let (out, err) = run_bytes(command, exe, args, allow_difference, None, MAX_OUTPUT)?;
    Ok((
        String::from_utf8(out).context("Git returned non-UTF-8 data. Use an external viewer.")?,
        err,
    ))
}

fn run_bytes(
    mut command: Command,
    exe: &str,
    args: &[&str],
    allow_difference: bool,
    input: Option<Vec<u8>>,
    limit: usize,
) -> Result<(Vec<u8>, Vec<u8>)> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {exe}. Check the installation and PATH."))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || drain(stdout, limit));
    let err = std::thread::spawn(move || drain(stderr, MAX_OUTPUT));
    let writer = input.map(|data| {
        let mut stdin = child.stdin.take().unwrap();
        std::thread::spawn(move || stdin.write_all(&data))
    });
    // Wait on the actual child process on Windows. Polling every 8 ms used
    // to add a scheduler tick to each batch of short Git commands.
    #[cfg(windows)]
    let status = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::WaitForSingleObject,
        };
        // SAFETY: the child owns this process handle for the entire wait.
        let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 90_000) };
        if wait != WAIT_OBJECT_0 {
            let error = std::io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            if wait == WAIT_TIMEOUT {
                bail!("{exe} timed out. Inspect the result before retrying.");
            }
            return Err(error).context("Could not wait for command");
        }
        child.wait()?
    };
    #[cfg(not(windows))]
    let start = Instant::now();
    #[cfg(not(windows))]
    let status = loop {
        if let Some(code) = child.try_wait()? {
            break code;
        }
        if start.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{exe} timed out. Inspect the result before retrying.");
        }
        std::thread::sleep(Duration::from_millis(8));
    };
    let out = out
        .join()
        .map_err(|_| anyhow!("Missing command output"))??;
    let err = err
        .join()
        .map_err(|_| anyhow!("Missing command diagnostics"))??;
    if !(status.success() || allow_difference && status.code() == Some(1)) {
        let message = if err.is_empty() { &out } else { &err };
        let message = String::from_utf8_lossy(message);
        let redacted =
            regex::Regex::new(r"(?i)https?://[^\s/@]+@")?.replace_all(&message, "https://");
        bail!(
            "{exe} failed. {}",
            redacted.trim().chars().take(2000).collect::<String>()
        );
    }
    if let Some(writer) = writer {
        writer
            .join()
            .map_err(|_| anyhow!("Command input failed"))??;
    }
    ensure!(
        out.len() <= limit,
        "Command output exceeds {} MiB. Narrow the selection.",
        limit / (1024 * 1024)
    );
    Ok((out, err))
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    run(root, "git", args, false)
}
fn line(root: &Path, args: &[&str]) -> Result<String> {
    Ok(git(root, args)?.trim_end_matches(['\r', '\n']).to_owned())
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Change {
    path: String,
    from: Option<String>,
    staged: String,
    unstaged: String,
}
fn parse_status(raw: &str) -> Result<Vec<Change>> {
    let mut parts = raw.split_terminator('\0');
    let mut rows = vec![];
    while let Some(entry) = parts.next() {
        ensure!(
            entry.as_bytes().get(2) == Some(&b' ') && entry.len() > 3,
            "Invalid Git status"
        );
        let x = entry.get(..1).context("Invalid Git status")?;
        let y = entry.get(1..2).context("Invalid Git status")?;
        let from = if matches!(x, "R" | "C") || matches!(y, "R" | "C") {
            Some(parts.next().context("Incomplete rename")?.into())
        } else {
            None
        };
        rows.push(Change {
            path: entry[3..].into(),
            from,
            staged: if x == "?" {
                String::new()
            } else {
                x.trim().into()
            },
            unstaged: y.trim().into(),
        });
    }
    Ok(rows)
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
struct State {
    root: PathBuf,
    identity: String,
    head: String,
    branch: String,
    index: String,
    changes: Vec<Change>,
}

fn repository_identity(root: &Path, meta: &Path) -> Result<String> {
    Ok(hash(format!(
        "{root:?}{meta:?}{:?}",
        fs::metadata(meta)?.created().ok()
    )))
}

fn checkout(root: &Path) -> Result<(String, String, String)> {
    // Resolve both forms of HEAD in one Git process. --revs-only omits
    // unresolved revisions (an unborn branch), rather than echoing "HEAD".
    let locations = line(
        root,
        &[
            "rev-parse",
            "--show-toplevel",
            "--absolute-git-dir",
            "--revs-only",
            "HEAD",
            "--symbolic-full-name",
            "HEAD",
        ],
    )?;
    let mut lines = locations.lines();
    let top = lines.next().context("Missing repository root")?;
    let git_dir = lines.next().context("Missing Git directory")?;
    ensure!(
        canonical(Path::new(top))? == root,
        "Open the repository root for Git operations. Root is {top}"
    );
    let meta = canonical(Path::new(git_dir))?;
    let identity = repository_identity(root, &meta)?;
    let Some(head) = lines.next() else {
        let branch = line(root, &["branch", "--show-current"])?;
        ensure!(
            !branch.is_empty()
                && line(
                    root,
                    &[
                        "for-each-ref",
                        "--format=%(objectname)",
                        &format!("refs/heads/{branch}"),
                    ],
                )?
                .is_empty(),
            "Could not verify unborn branch."
        );
        return Ok((identity, String::new(), branch));
    };
    let branch = match lines.next().context("Missing HEAD reference")? {
        "HEAD" => "",
        name => name
            .strip_prefix("refs/heads/")
            .context("Unexpected HEAD reference")?,
    };
    ensure!(
        matches!(head.len(), 40 | 64)
            && head.bytes().all(|b| b.is_ascii_hexdigit())
            && lines.next().is_none(),
        "Unexpected repository revision"
    );
    Ok((identity, head.into(), branch.into()))
}

fn state(root: &Path) -> Result<State> {
    Ok(read_state(root, false)?.0)
}

fn checkpoint_state(root: &Path) -> Result<(State, Paths)> {
    read_state(root, true)
}

fn cli_state(root: &Path) -> Result<(State, String)> {
    // Avoid scanning a parent repository for a subfolder or plain workspace.
    let checked = if root.join(".git").try_exists()? {
        None
    } else {
        Some(checkout(root)?)
    };
    // Independent, read-only Git processes with optional index writes disabled.
    // Checkpoint capture still checks state again after inspecting the files.
    std::thread::scope(|scope| -> Result<_> {
        let index = scope.spawn(|| git(root, &["ls-files", "--stage", "-z"]));
        let status = scope.spawn(|| {
            git(
                root,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=all",
                    "--renames",
                ],
            )
        });
        let (identity, head, branch) = match checked {
            Some(value) => value,
            None => checkout(root)?,
        };
        let entries = index.join().map_err(|_| anyhow!("Index read failed"))??;
        let changes = parse_status(&status.join().map_err(|_| anyhow!("Status read failed"))??)?;
        Ok((
            State {
                root: root.into(),
                identity,
                head,
                branch,
                index: hash(&entries),
                changes,
            },
            entries,
        ))
    })
}

fn read_state(root: &Path, collect_paths: bool) -> Result<(State, Paths)> {
    // Validate a plain folder first, before running any worktree-wide commands.
    if !root.join(".git").try_exists()? {
        checkout(root)?;
    }
    std::thread::scope(|scope| -> Result<_> {
        let ignored = collect_paths.then(|| {
            scope.spawn(|| {
                git(
                    root,
                    &[
                        "ls-files",
                        "-z",
                        "--cached",
                        "--ignored",
                        "--exclude-standard",
                    ],
                )
            })
        });
        let (state, entries) = match native::read(root) {
            Some(value) => value,
            None => cli_state(root)?,
        };
        let mut paths = Paths::new();
        if let Some(ignored) = ignored {
            // --stage -z has one tab before each unquoted path. Conflicting
            // index stages collapse to a single path in the set.
            for entry in entries.split_terminator('\0') {
                let (_, path) = entry.split_once('\t').context("Invalid Git index entry")?;
                paths.insert(path.to_owned());
            }
            paths.extend(
                state
                    .changes
                    .iter()
                    .filter(|row| row.unstaged == "?")
                    .map(|row| row.path.clone()),
            );
            let ignored = ignored
                .join()
                .map_err(|_| anyhow!("Ignore check failed"))??;
            for path in ignored.split_terminator('\0') {
                paths.remove(path);
            }
        }
        Ok((state, paths))
    })
}

fn database(dir: &Path) -> Result<Connection> {
    fs::create_dir_all(dir)?;
    let db = Connection::open(dir.join("git.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("
        PRAGMA journal_mode=WAL;
        PRAGMA synchronous=FULL;
        PRAGMA foreign_keys=ON;
        PRAGMA secure_delete=ON;
        CREATE TABLE IF NOT EXISTS expired (
            root TEXT NOT NULL, thread TEXT NOT NULL, run TEXT NOT NULL, PRIMARY KEY(root,thread,run));
        CREATE TABLE IF NOT EXISTS turns (
            id INTEGER PRIMARY KEY, root TEXT NOT NULL, thread TEXT NOT NULL, run TEXT NOT NULL,
            started TEXT NOT NULL, before TEXT NOT NULL, after TEXT, UNIQUE(root,thread,run));
        CREATE TABLE IF NOT EXISTS blobs (hash TEXT PRIMARY KEY, data BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS images (
            turn INTEGER REFERENCES turns ON DELETE CASCADE, hash TEXT REFERENCES blobs,
            PRIMARY KEY(turn,hash));
        CREATE INDEX IF NOT EXISTS by_hash ON images(hash);
        CREATE TRIGGER IF NOT EXISTS prune_unused_blob AFTER DELETE ON images
        WHEN NOT EXISTS(SELECT 1 FROM images WHERE hash=OLD.hash)
        BEGIN DELETE FROM blobs WHERE hash=OLD.hash; END;
        CREATE TABLE IF NOT EXISTS owned (
            path TEXT PRIMARY KEY, repo TEXT NOT NULL, base TEXT NOT NULL, branch TEXT NOT NULL, identity TEXT);
    ")?;
    Ok(db)
}

// Serialize mutations with turn boundaries in this checkout only. Other tasks
// can still finish their checkpoints during a slow remote operation.
type CheckoutLocks = BTreeMap<PathBuf, Weak<Mutex<()>>>;
static WRITERS: LazyLock<Mutex<CheckoutLocks>> = LazyLock::new(Default::default);
fn checkout_lock(root: &Path) -> Result<Arc<Mutex<()>>> {
    let mut locks = WRITERS
        .lock()
        .map_err(|_| anyhow!("Checkout lock unavailable"))?;
    locks.retain(|_, weak| weak.strong_count() > 0);
    if let Some(live) = locks.get(root).and_then(Weak::upgrade) {
        return Ok(live);
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(root.to_owned(), Arc::downgrade(&lock));
    Ok(lock)
}
// Checkpoint boundaries are serialized, but several runs may be between
// their boundaries. The flag stays true once a run has overlapped a peer.
type ActiveTurns = BTreeMap<PathBuf, BTreeMap<String, bool>>;
static ACTIVE: LazyLock<Mutex<ActiveTurns>> = LazyLock::new(Default::default);
fn idle(path: &Path) -> Result<()> {
    ensure!(
        !ACTIVE
            .lock()
            .map_err(|_| anyhow!("Turn state unavailable"))?
            .contains_key(path),
        "A task is active in this checkout. Wait for it to finish."
    );
    Ok(())
}

// The thread card only needs a small summary. Avoid collecting status entries,
// hashing files, warming checkpoints or contacting a remote on every open.
fn thread_summary(root: &Path) -> Value {
    let host = std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s} (Windows)"))
        .unwrap_or_else(|| "Windows".into());
    let mut card = json!({"host":host,"editors":crate::desktop::project_editors(),"checkout":"Local checkout","branch":null,
        "base":null,"added":null,"removed":null});
    let Ok(info) = line(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--revs-only",
            "HEAD",
            "--symbolic-full-name",
            "HEAD",
        ],
    ) else {
        return card;
    };
    let mut refs = info.lines();
    let (Some(git_dir), Some(common_dir)) = (refs.next(), refs.next()) else {
        return card;
    };
    if git_dir != common_dir {
        card["checkout"] = json!("Git worktree");
    }
    if refs.next().is_none() {
        card["branch"] = json!(line(root, &["branch", "--show-current"]).ok());
        return card;
    }
    let name = refs.next().and_then(|s| s.strip_prefix("refs/heads/"));
    card["branch"] = json!(name.unwrap_or("Detached HEAD"));
    let upstream = name
        .and_then(|_| line(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).ok())
        .filter(|s| !s.is_empty());
    let revision = if upstream.is_some() {
        "@{upstream}"
    } else {
        "HEAD"
    };
    card["base"] = json!(upstream.as_deref().unwrap_or("HEAD"));
    // Shortstat reports tracked files, including staged and unstaged edits.
    // Git runs with LC_ALL=C. A clean or binary-only diff has no +/- fields.
    if let Ok(stats) = line(
        root,
        &[
            "diff",
            "--shortstat",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            revision,
            "--",
        ],
    ) {
        let count = |suffix: &str| {
            stats
                .split(',')
                .find(|s| s.ends_with(suffix))
                .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
                .unwrap_or(0)
        };
        card["added"] = json!(count("(+)"));
        card["removed"] = json!(count("(-)"));
    }
    card
}

fn handle(dir: &Path, action: &str, p: &Value) -> Result<Value> {
    if matches!(action, "checkpointStorage" | "purgeDeleted") {
        return checkpoints::storage(dir, action, p);
    }
    let root = canonical(Path::new(field(p, "cwd")?))?;
    ensure!(root.is_dir(), "Choose an existing folder.");
    match action {
        "threadSummary" => return Ok(thread_summary(&root)),
        "branchRefs" => {
            let refs = line(
                &root,
                &[
                    "for-each-ref",
                    "--sort=-committerdate",
                    "--format=%(if)%(symref)%(then)%(else)%(refname:short)%(end)",
                    "refs/heads",
                    "refs/remotes",
                ],
            )?;
            let branches: Vec<_> = refs.lines().filter(|s| !s.is_empty()).collect();
            return Ok(json!(branches));
        }
        "compareRevision" => return revisions::list(&root, p),
        "projectIcon" => return Ok(json!(favicon::find(&root))),
        "branch" => {
            let branch = line(&root, &["branch", "--show-current"])?;
            if p["warm"] == true {
                checkpoints::schedule_warm(dir, &root);
            }
            return Ok(json!(if branch.is_empty() {
                "Detached HEAD"
            } else {
                &branch
            }));
        }
        "status" => return Ok(serde_json::to_value(state(&root)?)?),
        "files" | "read" | "open" | "reveal" | "diff" | "validate" => {
            return files::handle(dir, &root, action, p)
        }
        _ => {}
    }
    let mut db = database(dir)?;
    match action {
        "summaries" | "history" | "turn" | "restorePreview" => {
            return checkpoints::review(&db, &root, action, p)
        }
        "worktrees" | "worktreePreview" | "commitPreview" | "pushPreview" | "prPreview" | "prs"
        | "stagePreview" | "unstagePreview" => return delivery::handle(dir, &db, &root, action, p),
        _ => {}
    }
    // Keep the reservation with the blocking worker even if the IPC waiter
    // disappears. Reads and previews returned above. Checkpoints run under
    // the turn lease, rewind holds its own lease through commit or recovery,
    // and worktree creation writes to a separate checkout.
    let _mutation = match action {
        "before" | "after" | "rewindPreview" | "rewindApply" | "rewindUndo" | "worktree" => None,
        _ => Some(crate::lease::acquire(&root).map_err(anyhow::Error::msg)?),
    };
    let lock = checkout_lock(&root)?;
    let _guard = lock
        .lock()
        .map_err(|_| anyhow!("Checkout lock unavailable"))?;
    if matches!(action, "before" | "after") {
        return checkpoints::capture(&mut db, &root, action, p);
    }
    if action != "worktree" {
        idle(&root)?;
    }
    if action == "restore" {
        return checkpoints::restore(dir, &db, &root, p);
    }
    if matches!(action, "rewindPreview" | "rewindApply" | "rewindUndo") {
        return checkpoints::rewind(dir, &db, &root, action, p);
    }
    delivery::handle(dir, &db, &root, action, p)
}

pub async fn dispatch(
    app: tauri::AppHandle,
    dir: PathBuf,
    action: String,
    payload: Value,
) -> Result<Value, String> {
    let event = matches!(
        action.as_str(),
        "before"
            | "after"
            | "stage"
            | "unstage"
            | "commit"
            | "restore"
            | "rewindApply"
            | "rewindUndo"
            | "worktree"
            | "remove"
            | "push"
            | "pr"
    )
    .then(|| json!({"cwd":payload["cwd"],"action":action}));
    let started = std::time::Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || {
        handle(&dir, &action, &payload).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?;
    if let Some(mut data) = event {
        if let Ok(stats) = &result {
            if stats["inspectionMs"].is_number() {
                data["checkpoint"] = json!({
                    "elapsedMs":started.elapsed().as_millis(),
                    "inspectionMs":stats["inspectionMs"],
                    "persistenceMs":stats["persistenceMs"],
                    "warmed":stats["warmed"],
                    "gitBlobs":stats["gitBlobs"],
                    "directReuse":stats["directReuse"],
                    "captured":stats["captured"],
                    "reused":stats["reused"],
                    "avoidedOpens":stats["avoidedOpens"]
                });
            }
        }
        let _ = app.emit_to("main", "zero:git", data);
    }
    result
}
