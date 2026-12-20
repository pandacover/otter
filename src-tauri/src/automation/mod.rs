mod actions;
mod jobs;
mod process;
#[cfg(test)]
mod tests;
mod watch;

use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
fn label(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 100
            && name.trim() == name
            && !name.contains(['/', '\\'])
            && !name
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "Use a name of 1–100 bytes without slashes or control characters"
    );
    Ok(())
}
fn field<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p[key].as_str().with_context(|| format!("Missing {key}"))
}
fn connect(dir: &Path) -> Result<Connection> {
    let db = Connection::open(dir.join("automation.sqlite"))?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    Ok(db)
}

fn migrate(db: &mut Connection) -> Result<()> {
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(version <= 1, "This automation database needs a newer Zero");
    let tx = db.transaction()?;
    tx.execute_batch("
        CREATE TABLE IF NOT EXISTS guidance(project TEXT PRIMARY KEY, body TEXT NOT NULL, enabled INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS local_actions(project TEXT,name TEXT,body TEXT NOT NULL,PRIMARY KEY(project,name));
        CREATE TABLE IF NOT EXISTS grants(project TEXT,key TEXT,revision TEXT,token TEXT,PRIMARY KEY(project,key));
        CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY,project TEXT,thread TEXT,name TEXT,plan TEXT,
            interval INTEGER,next INTEGER,zone TEXT DEFAULT 'UTC',policy TEXT DEFAULT 'skip',UNIQUE(project,name));
        CREATE INDEX IF NOT EXISTS due ON jobs(next);
        CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY,project TEXT UNIQUE,thread TEXT,name TEXT,job TEXT,
            current_step INTEGER,state TEXT,preview TEXT,started INTEGER);
        CREATE TABLE IF NOT EXISTS activity(id TEXT PRIMARY KEY,project TEXT,thread TEXT,kind TEXT,title TEXT,detail TEXT,at INTEGER);
        CREATE INDEX IF NOT EXISTS timeline ON activity(project,at DESC);
        PRAGMA user_version=1;
    ")?;
    watch::migrate(&tx)?;
    jobs::recover(&tx)?;
    jobs::skip_offline(&tx, now())?;
    tx.commit()?;
    Ok(())
}

fn activity(
    db: &Connection,
    project: &str,
    thread: &str,
    kind: &str,
    title: &str,
    detail: &str,
    at: i64,
) -> Result<Value> {
    let key = id();
    db.execute(
        "INSERT INTO activity VALUES(?,?,?,?,?,?,?)",
        params![key, project, thread, kind, title, detail, at],
    )?;
    Ok(json!({"id":key,"project":project,"threadId":thread,"kind":kind,"title":title,"at":at}))
}

fn rows(
    db: &Connection,
    sql: &str,
    project: &str,
    mut read: impl FnMut(&rusqlite::Row) -> rusqlite::Result<Value>,
) -> Result<Vec<Value>> {
    Ok(db
        .prepare(sql)?
        .query_map([project], |r| read(r))?
        .collect::<rusqlite::Result<_>>()?)
}

fn guide(db: &Connection, project: &str) -> Result<(String, bool)> {
    Ok(db
        .query_row(
            "SELECT body,enabled FROM guidance WHERE project=?",
            [project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

fn save_guidance(db: &Connection, project: &str, body: &str, enabled: bool) -> Result<()> {
    ensure!(body.len() <= 16384, "Guidance exceeds 16 KiB");
    if body.trim().is_empty() {
        db.execute("DELETE FROM guidance WHERE project=?", [project])?;
    } else {
        db.execute(
            "INSERT OR REPLACE INTO guidance VALUES(?,?,?)",
            params![project, body, enabled],
        )?;
    }
    Ok(())
}

fn snapshot(db: &Connection, project: &str) -> Result<Value> {
    let jobs=rows(db,"SELECT id,thread,name,plan,interval,next,zone,policy FROM jobs WHERE project=? ORDER BY name",project,|r|{
        let body:String=r.get(3)?;
        Ok(json!({"id":r.get::<_,String>(0)?,"threadId":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,
            "plan":serde_json::from_str::<Value>(&body).unwrap_or_default(),"interval":r.get::<_,Option<i64>>(4)?,
            "next":r.get::<_,Option<i64>>(5)?,"zone":r.get::<_,String>(6)?,"policy":r.get::<_,String>(7)?}))
    })?;
    let history=rows(db,"SELECT id,thread,kind,title,at FROM activity WHERE project=? ORDER BY rowid DESC LIMIT 100",project,|r|{
        Ok(json!({"id":r.get::<_,String>(0)?,"threadId":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?,
            "title":r.get::<_,String>(3)?,"at":r.get::<_,i64>(4)?}))
    })?;
    let runs = rows(
        db,
        "SELECT id,thread,name,current_step,state,preview,started FROM runs WHERE project=?",
        project,
        |r| {
            Ok(
                json!({"id":r.get::<_,String>(0)?,"threadId":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,
            "step":r.get::<_,i64>(3)?,"state":r.get::<_,String>(4)?,"preview":r.get::<_,String>(5)?,"started":r.get::<_,i64>(6)?}),
            )
        },
    )?;
    Ok(
        json!({"project":project,"jobs":jobs,"history":history,"runs":runs,"watches":watch::list(db,project)?}),
    )
}

fn handle(app: &AppHandle, dir: &Path, action: &str, p: Value) -> Result<Value> {
    if action == "cancel" {
        jobs::cancel(field(&p, "id")?, field(&p, "threadId")?)?;
        return Ok(Value::Null);
    }
    let project = &actions::root(field(&p, "cwd")?)?;
    let mut db = connect(dir)?;
    match action {
        "guidance" => {
            let (text, enabled) = guide(&db, project)?;
            return Ok(json!({"text":if enabled{text}else{String::new()}}));
        }
        "context" => {
            let (text, enabled) = guide(&db, project)?;
            return Ok(json!({"text":text,"enabled":enabled,"skills":actions::skills(project)}));
        }
        "actions" => {
            let (actions, errors) = actions::list(&db, project)?;
            return Ok(json!({"actions":actions,"errors":errors}));
        }
        "list" => return snapshot(&db, project),
        "detail" => {
            let detail: String = db.query_row(
                "SELECT detail FROM activity WHERE project=? AND id=?",
                params![project, field(&p, "id")?],
                |r| r.get(0),
            )?;
            return Ok(json!({"detail":detail}));
        }
        _ => {}
    }
    let thread = field(&p, "threadId")?;
    ensure!(!thread.is_empty() && thread.len() <= 256, "Select a thread");
    if action == "run" {
        let job = jobs::manual(&db, project, thread, &p)?;
        let run_id = jobs::start(app, &mut db, dir, job, None)?;
        return Ok(json!({"id":run_id}));
    }
    if action == "approve" {
        jobs::approve(
            &mut db,
            project,
            thread,
            field(&p, "id")?,
            p["step"].as_u64().context("Missing step")? as usize,
        )?;
        return Ok(Value::Null);
    }
    let tx = db.transaction()?;
    let title = match action {
        "saveGuidance" => {
            save_guidance(
                &tx,
                project,
                field(&p, "text")?,
                p["enabled"].as_bool().context("Missing enabled")?,
            )?;
            "Updated guidance".into()
        }
        "saveAction" => {
            let def: actions::Definition = serde_json::from_value(p["definition"].clone())?;
            let title = format!("Added {}", def.name);
            actions::save(&tx, project, def)?;
            title
        }
        "trust" => {
            let key = field(&p, "key")?;
            actions::trust(&tx, project, key, field(&p, "revision")?)?;
            format!("Trusted {key}")
        }
        "revoke" | "removeAction" => {
            let key = field(&p, "key")?;
            tx.execute(
                "DELETE FROM grants WHERE project=? AND key=?",
                params![project, key],
            )?;
            if action == "removeAction" {
                let name = key
                    .strip_prefix("Local/")
                    .context("Only local actions can be removed")?;
                tx.execute(
                    "DELETE FROM local_actions WHERE project=? AND name=?",
                    params![project, name],
                )?;
            }
            format!("Cleared permission for {key}")
        }
        "saveJob" => jobs::save(&tx, project, thread, &p, now())?,
        "removeJob" => {
            ensure!(
                tx.execute(
                    "DELETE FROM jobs WHERE project=? AND id=?",
                    params![project, field(&p, "id")?]
                )? == 1,
                "Workflow no longer exists"
            );
            "Removed workflow".into()
        }
        "watch" => {
            watch::add(&tx, project, thread, field(&p, "url")?, now())?;
            "Watching pull request".into()
        }
        "unwatch" => {
            watch::remove(&tx, project, field(&p, "id")?)?;
            "Removed pull request watch".into()
        }
        _ => bail!("Unknown automation action"),
    };
    let event = activity(
        &tx,
        project,
        thread,
        "settings",
        &title,
        p["revision"].as_str().unwrap_or_default(),
        now(),
    )?;
    tx.commit()?;
    if action == "watch" {
        HAS_WATCHES.store(true, Ordering::SeqCst)
    }
    if action == "saveJob" && !p["interval"].is_null() {
        HAS_JOBS.store(true, Ordering::SeqCst)
    }
    emit(app, event);
    wake();
    Ok(Value::Null)
}

fn emit(app: &AppHandle, event: Value) {
    let _ = app.emit("zero:automation", event);
}
fn failure(app: &AppHandle) {
    emit(
        app,
        json!({"kind":"error","title":"Automation storage unavailable. Check disk space and restart Zero."}),
    )
}
pub async fn dispatch(
    app: AppHandle,
    dir: PathBuf,
    action: String,
    payload: Value,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || handle(&app, &dir, &action, payload))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

// Separate clocks prevent a slow network request from delaying a local schedule.
static JOBS: Notify = Notify::const_new();
static WATCHES: Notify = Notify::const_new();
static HAS_JOBS: AtomicBool = AtomicBool::new(false);
static HAS_WATCHES: AtomicBool = AtomicBool::new(false);
fn wake() {
    JOBS.notify_one();
    WATCHES.notify_one();
}
pub fn active() -> bool {
    HAS_JOBS.load(Ordering::SeqCst) || HAS_WATCHES.load(Ordering::SeqCst) || jobs::active()
}
pub fn running() -> bool {
    jobs::active()
}
pub fn shutdown() {
    jobs::shutdown()
}

fn tick(app: &AppHandle, dir: &Path, pr: bool) -> Result<Option<i64>> {
    let mut db = connect(dir)?;
    if pr {
        for event in watch::tick(&mut db, now())? {
            emit(app, event)
        }
        watch::next(&db)
    } else {
        jobs::tick(app, &mut db, dir, now())?;
        jobs::next(&db)
    }
}

async fn scheduler(app: AppHandle, dir: PathBuf, pr: bool) {
    let (signal, flag) = if pr {
        (&WATCHES, &HAS_WATCHES)
    } else {
        (&JOBS, &HAS_JOBS)
    };
    loop {
        let (a, d) = (app.clone(), dir.clone());
        let result = tauri::async_runtime::spawn_blocking(move || tick(&a, &d, pr)).await;
        match result {
            Ok(Ok(None)) => {
                flag.store(false, Ordering::SeqCst);
                signal.notified().await;
            }
            Ok(Ok(Some(next))) => {
                flag.store(true, Ordering::SeqCst);
                let seconds = (next - now()).clamp(0, 30) as u64;
                let _ = tokio::time::timeout(Duration::from_secs(seconds), signal.notified()).await;
            }
            _ => {
                failure(&app);
                let _ = tokio::time::timeout(Duration::from_secs(60), signal.notified()).await;
            }
        }
    }
}

pub fn init(app: &AppHandle, dir: &Path) -> Result<(), String> {
    (|| -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut db = connect(dir)?;
        migrate(&mut db)?;
        HAS_JOBS.store(jobs::next(&db)?.is_some(), Ordering::SeqCst);
        HAS_WATCHES.store(watch::next(&db)?.is_some(), Ordering::SeqCst);
        for pr in [true, false] {
            tauri::async_runtime::spawn(scheduler(app.clone(), dir.to_owned(), pr));
        }
        Ok(())
    })()
    .map_err(|e| e.to_string())
}
