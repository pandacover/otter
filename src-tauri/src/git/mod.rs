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
mod files;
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

fn drain(mut pipe: impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![];
    pipe.by_ref()
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_end(&mut bytes)?;
    std::io::copy(&mut pipe, &mut std::io::sink())?;
    Ok(bytes)
}

fn run(root: &Path, exe: &str, args: &[&str], allow_difference: bool) -> Result<String> {
    let mut child = program(exe, root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Could not start {exe}. Check the installation and PATH."))?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || drain(stdout));
    let err = std::thread::spawn(move || drain(stderr));
    let start = Instant::now();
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
    ensure!(
        out.len() <= MAX_OUTPUT,
        "Command output exceeds 8 MiB. Narrow the selection."
    );
    String::from_utf8(out).context("Git returned non-UTF-8 data. Use an external viewer.")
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

fn state(root: &Path) -> Result<State> {
    let top = line(root, &["rev-parse", "--show-toplevel"])?;
    ensure!(
        canonical(Path::new(&top))? == root,
        "Open the repository root for Git operations. Root is {top}"
    );
    let meta = canonical(Path::new(&line(
        root,
        &["rev-parse", "--absolute-git-dir"],
    )?))?;
    let identity = hash(format!(
        "{root:?}{meta:?}{:?}",
        fs::metadata(&meta)?.created().ok()
    ));
    let branch = line(root, &["branch", "--show-current"])?;
    let head = match line(root, &["rev-parse", "--verify", "HEAD"]) {
        Ok(s) => s,
        Err(_)
            if !branch.is_empty()
                && line(
                    root,
                    &[
                        "for-each-ref",
                        "--format=%(objectname)",
                        &format!("refs/heads/{branch}"),
                    ],
                )?
                .is_empty() =>
        {
            String::new()
        }
        Err(e) => return Err(e),
    };
    let index = hash(git(root, &["ls-files", "--stage", "-z"])?);
    let changes = parse_status(&git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--renames",
        ],
    )?)?;
    Ok(State {
        root: root.into(),
        identity,
        head,
        branch,
        index,
        changes,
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
        CREATE TABLE IF NOT EXISTS turns (
            id INTEGER PRIMARY KEY, root TEXT NOT NULL, thread TEXT NOT NULL, run TEXT NOT NULL,
            started TEXT NOT NULL, before TEXT NOT NULL, after TEXT, UNIQUE(root,thread,run));
        CREATE TABLE IF NOT EXISTS blobs (hash TEXT PRIMARY KEY, data BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS images (
            turn INTEGER REFERENCES turns ON DELETE CASCADE, hash TEXT REFERENCES blobs,
            PRIMARY KEY(turn,hash));
        CREATE INDEX IF NOT EXISTS by_hash ON images(hash);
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
static ACTIVE: LazyLock<Mutex<BTreeMap<PathBuf, String>>> = LazyLock::new(Default::default);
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

fn handle(dir: &Path, action: &str, p: &Value) -> Result<Value> {
    let root = canonical(Path::new(field(p, "cwd")?))?;
    ensure!(root.is_dir(), "Choose an existing folder.");
    match action {
        "status" => return Ok(serde_json::to_value(state(&root)?)?),
        "files" | "read" | "open" | "reveal" | "diff" | "validate" => {
            return files::handle(dir, &root, action, p)
        }
        _ => {}
    }
    let mut db = database(dir)?;
    match action {
        "history" | "turn" | "restorePreview" => return checkpoints::review(&db, &root, action, p),
        "worktrees" | "worktreePreview" | "commitPreview" | "pushPreview" | "prPreview" | "prs"
        | "stagePreview" | "unstagePreview" => return delivery::handle(dir, &db, &root, action, p),
        _ => {}
    }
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
            | "worktree"
            | "remove"
            | "push"
            | "pr"
    )
    .then(|| json!({"cwd":payload["cwd"],"action":action}));
    let result = tauri::async_runtime::spawn_blocking(move || {
        handle(&dir, &action, &payload).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?;
    if let Some(data) = event {
        let _ = app.emit_to("main", "zero:git", data);
    }
    result
}
