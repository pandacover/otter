//! The webview is a subscriber. The process, SQLite writer, decisions and
//! checkout leases survive window destruction and are owned by this service.
mod agents;
mod attachments;
mod branch;
mod compare;
mod controls;
mod events;
mod journal;
mod native_tools;
mod orchestration;
mod permissions;
mod prediction;
mod profile;
mod protocol;
mod runs;
mod speed;
mod store;
#[cfg(test)]
mod tests;

use protocol::{Client, Event};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        OnceLock,
    },
};
use store::Store;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, oneshot, Mutex};

type R<T> = Result<T, String>;
type Job = Box<dyn FnOnce(&mut Store) + Send>;
trait Msg<T> {
    fn msg(self) -> R<T>;
}
impl<T, E: std::fmt::Display> Msg<T> for Result<T, E> {
    fn msg(self) -> R<T> {
        self.map_err(|e| e.to_string())
    }
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn key(p: &Value, k: &str) -> R<String> {
    p[k].as_str()
        .filter(|v| !v.trim().is_empty() && !v.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| format!("Missing {k}."))
}

struct Engine {
    app: Option<AppHandle>,
    dir: PathBuf,
    writer: mpsc::Sender<Job>,
    open_error: OnceLock<String>,
    client: Client,
    suggestions: prediction::Suggestions,
    bindings: Mutex<HashMap<String, native_tools::Binding>>,
    identity: Mutex<Value>,
    connection: Mutex<()>,
    generation: AtomicU64,
    live: Mutex<HashMap<String, Run>>,
    count: AtomicUsize,
    reserved: AtomicUsize,
    seq: AtomicU64,
    advance: mpsc::UnboundedSender<String>,
}
enum Checkpoint {
    None,
    Unavailable,
    Captured,
}
struct Run {
    native_tools: Option<native_tools::Tools>,
    id: String,
    thread: String,
    cwd: String,
    read_only: bool,
    _lease: Option<crate::lease::Lease>,
    generation: u64,
    native: String,
    turn: Option<String>,
    stopping: bool,
    dispatched: bool,
    checkpoint: Checkpoint,
    terminal: bool,
    finishing: bool,
    requests: HashMap<String, Pending>,
    agents: HashMap<String, Value>,
    items: HashMap<String, Value>,
    goal: bool,
}
struct Pending {
    wire: Value,
    public: Value,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

pub fn run_helper() -> bool {
    native_tools::run_helper()
}

pub fn active() -> bool {
    ENGINE.get().is_some_and(|e| {
        e.count.load(Ordering::Acquire) > 0
            || e.reserved.load(Ordering::Acquire) > 0
            || branch::active()
    })
}
pub fn shutdown() {
    native_tools::shutdown();
    if let Some(e) = ENGINE.get() {
        e.client.shutdown();
    }
}

pub fn init(app: &AppHandle, dir: &Path) -> R<()> {
    let (writer, mut jobs) = mpsc::channel::<Job>(128);
    let (tx, mut events) = mpsc::channel(512);
    let (advance, mut queue) = mpsc::unbounded_channel();
    let e = ENGINE.get_or_init(|| Engine {
        app: Some(app.clone()),
        dir: dir.into(),
        writer,
        open_error: OnceLock::new(),
        client: Client::isolated(tx, dir),
        suggestions: Default::default(),
        bindings: Default::default(),
        identity: Mutex::new(json!({"connected":false,"models":[]})),
        connection: Mutex::new(()),
        generation: AtomicU64::new(0),
        live: Mutex::new(HashMap::new()),
        count: AtomicUsize::new(0),
        reserved: AtomicUsize::new(0),
        seq: AtomicU64::new(0),
        advance,
    });
    std::thread::Builder::new()
        .name("zero-history".into())
        .spawn(move || {
            match Store::open(&e.dir).and_then(|s| {
                journal::init(&s.db)?;
                Ok(s)
            }) {
                Ok(mut store) => {
                    while let Some(job) = jobs.blocking_recv() {
                        job(&mut store)
                    }
                }
                Err(err) => {
                    let _ = e.open_error.set(err);
                }
            }
        })
        .msg()?;
    tauri::async_runtime::spawn(async move {
        while let Some(t) = queue.recv().await {
            if let Err(error) = e.send(json!({"threadId":t}), true).await {
                let _ = e.store("queue", json!({"threadId":t,"op":"pause"})).await;
                e.error(&t, error);
                e.changed(&t);
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            if let Err(error) = e.event(event).await {
                e.error("", error)
            }
        }
    });
    tauri::async_runtime::spawn(orchestration::scheduler(e));
    Ok(())
}

impl Engine {
    async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> R<T> + Send + 'static,
    ) -> R<T> {
        let (tx, rx) = oneshot::channel();
        self.writer
            .send(Box::new(move |s| {
                let _ = tx.send(f(s));
            }))
            .await
            .map_err(|_| {
                self.open_error
                    .get()
                    .cloned()
                    .unwrap_or_else(|| "History unavailable.".into())
            })?;
        rx.await.map_err(|_| {
            self.open_error
                .get()
                .cloned()
                .unwrap_or_else(|| "Could not save history.".into())
        })?
    }
    async fn store(&self, action: &str, p: Value) -> R<Value> {
        let a = action.to_owned();
        self.db(move |s| match a.as_str() {
            "queue" => {
                journal::edit(s, &p)?;
                Ok(Value::Null)
            }
            "runs" => journal::runs(&s.db, &key(&p, "threadId")?),
            _ => s.action(&a, &p),
        })
        .await
    }
    async fn thread(&self, t: &str) -> R<Value> {
        let id = t.to_owned();
        self.db(move |s| s.thread(&id)).await
    }
    async fn patch(&self, t: &str, fields: Value) -> R<()> {
        let usage = fields
            .get("usage")
            .cloned()
            .filter(|_| fields.as_object().is_some_and(|m| m.len() == 1));
        let id = t.to_owned();
        self.db(move |s| {
            s.db.execute(
                "UPDATE threads SET extra=json_patch(extra,?) WHERE id=?",
                params![fields.to_string(), id],
            )
            .msg()?;
            Ok(())
        })
        .await?;
        if let Some(usage) = usage {
            self.emit(json!({"kind":"usage","threadId":t,"usage":usage}));
        } else {
            self.changed(t);
        }
        Ok(())
    }
    fn emit(&self, mut value: Value) {
        if matches!(value["kind"].as_str(), Some("changed" | "writerActivity")) {
            orchestration::wake();
        }
        value["seq"] = json!(self.seq.fetch_add(1, Ordering::AcqRel) + 1);
        if let Some(app) = &self.app {
            let _ = app.emit("zero:session", value);
        }
    }
    fn changed(&self, t: &str) {
        self.emit(json!({"kind":"changed","threadId":t}))
    }
    fn writer_activity(&self, thread: &str, lease: &crate::lease::Lease) {
        self.emit(json!({"kind":"writerActivity","threadId":thread,
            "commandActive":lease.command_active(),"paths":lease.claimed_files()}));
    }
    async fn refresh_writer(&self, thread: &str) {
        let live = self.live.lock().await;
        if let Some(lease) = live.get(thread).and_then(|run| run._lease.as_ref()) {
            self.writer_activity(thread, lease);
        }
    }
    fn error(&self, t: &str, error: String) {
        self.emit(json!({"kind":"error","threadId":t,"error":error}))
    }
    async fn message(&self, m: Value) -> R<()> {
        let saved = self.db(move |s| s.message(&m)).await?;
        self.emit(json!({"kind":"message","threadId":saved["threadId"],"message":saved}));
        Ok(())
    }
    async fn snapshot(&self) -> R<Value> {
        let live = self.live.lock().await;
        let seq = self.seq.load(Ordering::Acquire);
        let mut value = self
            .db(|s| {
                let mut v = s.action("snapshot", &json!({}))?;
                v["queue"] = journal::list(&s.db, None)?;
                v["concurrency"] = json!(s
                    .db
                    .query_row(
                        "SELECT concurrency FROM session_settings WHERE id=1",
                        [],
                        |r| r.get::<_, i64>(0)
                    )
                    .msg()?);
                Ok(v)
            })
            .await?;
        if let Some(threads) = value["threads"].as_array_mut().filter(|_| !live.is_empty()) {
            let writers: Vec<_> = live
                .values()
                .filter_map(|r| {
                    let lease = r._lease.as_ref()?;
                    let owner = threads.iter().find(|t| t["id"] == r.thread)?;
                    let peer = json!({"id":r.thread, "title":owner["title"],
                        "paths":lease.claimed_files(), "commandActive":lease.command_active()});
                    Some((lease, &r.thread, peer))
                })
                .collect();
            for t in threads {
                if let Some(cwd) = t["cwd"].as_str() {
                    let peers: Vec<_> = writers
                        .iter()
                        .filter(|(lease, id, _)| {
                            t["id"] != id.as_str() && lease.overlaps(Path::new(cwd))
                        })
                        .map(|(_, _, peer)| peer.clone())
                        .collect();
                    if !peers.is_empty() {
                        t["writers"] = Value::Array(peers);
                    }
                }
            }
        }
        value["requests"] = json!(live
            .values()
            .flat_map(|r| r.requests.values().map(|p| &p.public))
            .collect::<Vec<_>>());
        value["seq"] = json!(seq);
        if let Some(fields) = self.identity.lock().await.as_object() {
            for (k, v) in fields {
                value[k] = v.clone();
            }
        }
        Ok(value)
    }
    async fn git(&self, action: &str, p: Value) -> R<Value> {
        crate::git::dispatch(
            self.app.clone().ok_or("Git unavailable.")?,
            self.dir.clone(),
            action.to_owned(),
            p,
        )
        .await
    }
}

pub(crate) async fn thread_directory(id: &str) -> R<PathBuf> {
    let engine = ENGINE.get().ok_or("Session service is starting.")?;
    let thread = engine.thread(id).await?;
    Ok(PathBuf::from(key(&thread, "cwd")?))
}

pub(crate) async fn studio_task(id: &str, guests: Option<&[Value]>) -> R<String> {
    let engine = ENGINE.get().ok_or("Session service is starting.")?;
    let owner = engine.thread(id).await?;
    if owner["archived"] == true {
        return Err("Restore the archived task before using Studio.".into());
    }
    if let Some(guests) = guests {
        if guests.len() > 8 {
            return Err("Share Studio with up to eight tasks.".into());
        }
        for guest in guests {
            let id = guest.as_str().ok_or("Missing guest task.")?;
            // Revoking access or pausing must never depend on guest availability.
            if !crate::studio::linked(id) {
                let task = engine.thread(id).await?;
                if task["archived"] == true || task["projectId"] != owner["projectId"] {
                    return Err("Choose an active task in this project.".into());
                }
            }
        }
    }
    Ok(
        match owner["projectId"].as_str().filter(|s| !s.is_empty()) {
            Some(project) => format!("project/{project}"),
            None => format!("scratch/{id}"),
        },
    )
}

pub async fn dispatch(app: AppHandle, _dir: PathBuf, action: String, p: Value) -> R<Value> {
    let e = ENGINE.get().ok_or("Session service is starting.")?;
    let t = p["threadId"].as_str().unwrap_or_default().to_owned();
    match action.as_str() {
        "snapshot" => e.snapshot().await,
        "orchestration" => orchestration::dashboard(e, t, p).await,
        "suggest" => e.suggest(&t, &key(&p, "runId")?).await,
        "cancelSuggestion" => {
            e.suggestions.cancel(&t, &key(&p, "runId")?);
            Ok(Value::Null)
        }
        "agents" => e.agents(&t, p["details"] == true).await,
        "history" | "search" | "storage" | "select" | "stashes" | "runs" | "reindex" => {
            e.store(&action, p).await
        }
        "permissionDefault" | "project" | "updateProject" | "create" | "update" | "delete"
        | "draft" | "stash" | "deleteStash" | "queue" => {
            let _lock = e.live.lock().await;
            if branch::rewinding(&t) {
                return Err("Wait for this task to finish rewinding.".into());
            }
            if (action == "delete" || (action == "update" && p["archived"] == true))
                && crate::studio::linked(&t)
            {
                return Err("Remove this task from Studio sharing or disconnect Blender before removing it.".into());
            }
            let resume = action == "queue" && p["op"] == "resume";
            let v = e.store(&action, p).await?;
            if resume {
                let _ = e.advance.send(t.clone());
            }
            if action != "draft" {
                e.changed(&t);
            }
            Ok(v)
        }
        "concurrency" => {
            let live = e.live.lock().await;
            if e.reserved.load(Ordering::Acquire) != 0 {
                return Err("Wait for comparison setup before changing parallel tasks.".into());
            }
            let n = p["limit"]
                .as_i64()
                .filter(|n| (1..=5).contains(n))
                .ok_or("Choose a limit from 1 to 5.")?;
            e.db(move |s| {
                s.db.execute("UPDATE session_settings SET concurrency=?", [n])
                    .msg()
            })
            .await?;
            drop(live);
            e.changed("");
            Ok(json!(n))
        }
        "previewAttachment" => {
            let result = e.db(move |s| attachments::preview(s, &p)).await?;
            if let Some(path) = result["video"].as_str() {
                app.asset_protocol_scope().allow_file(path).msg()?;
            }
            Ok(result)
        }
        "attach" => e.db(move |s| attachments::add(s, &e.dir, &p)).await,
        "cleanup" => e.db(move |s| attachments::cleanup(s, &e.dir)).await,
        "send" if p["mode"] == "steer" => e.steer(p).await,
        "send" if p.get("goalOp").is_none() => e.send(p, false).await,
        "branchAt" => e.branch_at(p).await,
        "rewind" => e.rewind(p).await,
        "stop" => e.stop(p).await,
        "answer" => e.answer(p).await,
        "connect" => e.connect(true).await.map(|(_, v)| v),
        "login" | "cancelLogin" | "fork" | "child" | "compare" | "goal" | "skills" | "compact"
        | "resumeTurn" | "reconcile" | "acknowledge" => e.control(&action, p).await,
        _ => Err("Unknown session action.".into()),
    }
}
