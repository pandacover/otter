//! Local history. The session worker serializes access to this connection.
//! No external actions are performed while a transaction is open.
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

mod fixture;
mod history;
#[cfg(test)]
mod tests;
mod workspace;

pub struct Store {
    pub db: Connection,
    dir: PathBuf,
    path: PathBuf,
}

fn key<'a>(p: &'a Value, field: &str) -> Result<&'a str> {
    p[field]
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .with_context(|| format!("Missing or invalid {field}."))
}

fn label<'a>(p: &'a Value, field: &str, fallback: &'a str) -> Result<&'a str> {
    if p[field].is_null() {
        return Ok(fallback);
    }
    let name = key(p, field)?.trim();
    ensure!(
        name.chars().count() <= 256,
        "{field} exceeds 256 characters."
    );
    Ok(name)
}

fn flag(p: &Value, field: &str, fallback: bool) -> Result<bool> {
    match p.get(field) {
        None | Some(Value::Null) => Ok(fallback),
        Some(Value::Bool(value)) => Ok(*value),
        _ => bail!("Expected a boolean for {field}."),
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn canonical_directory(path: &Path) -> Result<String> {
    ensure!(path.is_absolute(), "Choose a folder using its full path.");
    let resolved =
        fs::canonicalize(path).context("Folder unavailable. Choose its current location.")?;
    ensure!(resolved.is_dir(), "Choose a directory, not a file.");
    let path = resolved
        .to_str()
        .context("The folder path cannot be represented as Unicode.")?;
    #[cfg(windows)]
    if let Some(normal) = path.strip_prefix(r"\\?\") {
        if normal.as_bytes().get(1) == Some(&b':') {
            return Ok(normal.to_owned());
        }
    }
    Ok(path.to_owned())
}

fn decode(row: &Row<'_>, field: &str) -> rusqlite::Result<Value> {
    let index = row.as_ref().column_index(field)?;
    let text = row.get::<_, String>(index)?;
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn attachments(p: &Value) -> Result<String> {
    if p["attachments"].is_null() {
        return Ok("[]".into());
    }
    let files = p["attachments"]
        .as_array()
        .context("Invalid attachments.")?;
    ensure!(files.len() <= 8, "Attach up to eight files.");
    for file in files {
        let path = file.as_str().context("Invalid attachment reference.")?;
        ensure!(
            path.len() <= 131072 && !path.contains('\0') && Path::new(path).is_absolute(),
            "Choose attachments with the file picker."
        );
    }
    Ok(p["attachments"].to_string())
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let bench = matches!(std::env::var("ZERO_BENCH").as_deref(), Ok("C" | "D"));
        Self::open_profile(dir, bench).map_err(|e| format!("Could not open local history. {e:#}"))
    }

    fn open_profile(dir: &Path, bench: bool) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(if bench {
            "bench-session.sqlite"
        } else {
            "session.sqlite"
        });
        let mut db = Connection::open(&path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            version <= 1,
            "This history requires a newer version of Zero."
        );
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON;",
        )?;
        if version == 0 {
            // Version 1 only bootstraps an empty store. Refuse to adopt an
            // unversioned schema or silently replace a damaged database.
            let tx = db.transaction()?;
            ensure!(
                !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table')",
                    [],
                    |r| r.get::<_, bool>(0)
                )?,
                "Unrecognized local history format."
            );
            tx.execute_batch(include_str!("store/schema.sql"))?;
            tx.execute_batch(include_str!("store/index_insert.sql"))?;
            tx.commit()?;
        }
        db.execute_batch("CREATE TABLE IF NOT EXISTS permission_defaults (
            scope TEXT PRIMARY KEY NOT NULL, mode TEXT NOT NULL
        ) STRICT;")?;
        db.execute(
            "UPDATE threads SET status='needsReview'
            WHERE status IN ('starting','running','waiting','stopping')",
            [],
        )?;
        if bench {
            fixture::seed(&mut db, dir)?;
        }
        Ok(Self {
            db,
            dir: dir.to_owned(),
            path,
        })
    }

    pub fn action(&mut self, action: &str, p: &Value) -> Result<Value, String> {
        self.apply(action, p).map_err(|e| format!("{e:#}"))
    }

    pub fn thread(&self, id: &str) -> Result<Value, String> {
        self.lookup(id).map_err(|e| format!("{e:#}"))
    }

    pub fn message(&mut self, msg: &Value) -> Result<Value, String> {
        self.store_message(msg).map_err(|e| format!("{e:#}"))
    }

    fn apply(&mut self, action: &str, p: &Value) -> Result<Value> {
        match action {
            "snapshot" => self.snapshot(),
            "permissionDefault" => self.permission_default(p),
            "project" => self.project(p),
            "updateProject" => self.update_project(p),
            "create" | "createLinked" => self.create(p, action == "createLinked"),
            "update" => self.update(p),
            "history" => self.history(p),
            "search" => self.search(p),
            "reindex" => {
                self.db.execute(
                    "INSERT INTO message_index(message_index) VALUES('rebuild')",
                    [],
                )?;
                Ok(Value::Null)
            }
            "storage" => {
                let mut bytes = 0;
                for suffix in ["", "-wal", "-shm"] {
                    let mut name = self.path.as_os_str().to_owned();
                    name.push(suffix);
                    match fs::metadata(name) {
                        Ok(f) => bytes += f.len(),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                let owned_files = self.attachment_bytes()?;
                Ok(
                    json!({"bytes":bytes + owned_files,"databaseBytes":bytes,"attachmentBytes":owned_files}),
                )
            }
            "select" => {
                let id = key(p, "threadId")?;
                self.db.execute("UPDATE selection SET active_id=?", [id])?;
                Ok(Value::Null)
            }
            "draft" | "stash" | "stashes" | "deleteStash" => self.drafts(action, p),
            "delete" => {
                let id = key(p, "threadId")?;
                let thread = self.lookup(id)?;
                ensure!(
                    workspace::editable(&thread),
                    "Finish the run or resolve its status before deleting history."
                );
                self.db.execute("DELETE FROM threads WHERE id=?", [id])?;
                Ok(Value::Null)
            }
            _ => bail!("Unknown history action."),
        }
    }

    fn attachment_bytes(&self) -> Result<u64> {
        // Walk only our two-level attachment layout. Never follow links into
        // source folders or count the external files themselves.
        let root = self.dir.join("attachments");
        if !root.try_exists()? || fs::symlink_metadata(&root)?.file_type().is_symlink() {
            return Ok(0);
        }
        let mut total = 0;
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                for file in fs::read_dir(entry.path())? {
                    let meta = file?.metadata()?;
                    if meta.is_file() {
                        total += meta.len();
                    }
                }
            }
        }
        Ok(total)
    }

    fn drafts(&mut self, action: &str, p: &Value) -> Result<Value> {
        let thread = key(p, "threadId")?;
        match action {
            "stashes" => {
                let mut q = self.db.prepare(
                    "SELECT * FROM stashes WHERE thread_id=? ORDER BY created DESC,rowid DESC",
                )?;
                let items = q
                    .query_map([thread], |r| {
                        Ok(json!({
                            "id":r.get::<_,String>("id")?,"name":r.get::<_,String>("name")?,
                            "text":r.get::<_,String>("text")?,"attachments":decode(r,"attachments")?
                        }))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Value::Array(items))
            }
            "deleteStash" => {
                ensure!(
                    self.db.execute(
                        "DELETE FROM stashes WHERE thread_id=? AND id=?",
                        params![thread, key(p, "id")?]
                    )? == 1,
                    "Stash no longer exists."
                );
                Ok(Value::Null)
            }
            _ => {
                let text = p["text"].as_str().context("Draft text required.")?;
                ensure!(text.len() <= 2 * 1024 * 1024, "Draft exceeds 2 MiB.");
                let files = attachments(p)?;
                if action == "stash" {
                    let name = label(p, "name", "Saved draft")?;
                    let id = Uuid::new_v4().to_string();
                    self.db.execute(
                        "INSERT INTO stashes(id,thread_id,name,text,attachments,created)
                        VALUES(?,?,?,?,?,?)",
                        params![id, thread, name, text, files, now()],
                    )?;
                    return Ok(
                        json!({"id":id,"name":name,"text":text,"attachments":serde_json::from_str::<Value>(&files)?}),
                    );
                }
                let revision = if p["revision"].is_null() {
                    None
                } else {
                    Some(p["revision"].as_i64().context("Invalid draft revision.")?)
                };
                ensure!(
                    self.db.execute(
                        "UPDATE threads SET draft=?,attachments=?,revision=revision+1
                    WHERE id=? AND revision=coalesce(?,revision)",
                        params![text, files, thread, revision]
                    )? == 1,
                    "This draft changed elsewhere. Keep your text and reload the thread."
                );
                self.lookup(thread)
            }
        }
    }
}
