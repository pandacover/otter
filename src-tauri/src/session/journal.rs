use super::*;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn init(db: &Connection) -> R<()> {
    db.execute_batch("
        BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS session_settings(id INTEGER PRIMARY KEY, concurrency INTEGER NOT NULL);
        INSERT OR IGNORE INTO session_settings VALUES(1,2);
        CREATE TABLE IF NOT EXISTS runs(
            id TEXT PRIMARY KEY,thread TEXT REFERENCES threads(id) ON DELETE CASCADE,
            started INTEGER,ended INTEGER,status TEXT,turn TEXT,error TEXT,dispatched INTEGER DEFAULT 0);
        CREATE INDEX IF NOT EXISTS run_list ON runs(thread,started DESC);
        CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY,thread TEXT REFERENCES threads(id) ON DELETE CASCADE,at INTEGER,kind TEXT);
        CREATE TABLE IF NOT EXISTS decisions(token TEXT PRIMARY KEY,run TEXT REFERENCES runs(id) ON DELETE CASCADE,method TEXT,state TEXT,at INTEGER);
        CREATE TABLE IF NOT EXISTS queue(id TEXT PRIMARY KEY,thread TEXT REFERENCES threads(id) ON DELETE CASCADE,ordering INTEGER UNIQUE,paused INTEGER,body TEXT);
        CREATE INDEX IF NOT EXISTS queue_order ON queue(thread,ordering);
        CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY,hash TEXT,at INTEGER);
        UPDATE queue SET paused=1;
        UPDATE decisions SET state='expired' WHERE state='pending';
        UPDATE runs SET status='needsReview',error='Zero closed before the outcome was saved.' WHERE ended IS NULL;
        COMMIT;").msg()
}

pub(super) fn list(db: &Connection, thread: Option<&str>) -> R<Value> {
    let mut q = db
        .prepare(
            "SELECT id,paused,body FROM queue WHERE thread=coalesce(?1,thread) ORDER BY ordering",
        )
        .msg()?;
    let mut rows = q.query([thread]).msg()?;
    let mut items = vec![];
    while let Some(row) = rows.next().msg()? {
        let mut body: Value = serde_json::from_str(row.get_ref(2).msg()?.as_str().msg()?).msg()?;
        body["id"] = json!(row.get::<_, String>(0).msg()?);
        body["paused"] = json!(row.get::<_, bool>(1).msg()?);
        items.push(body);
    }
    Ok(json!(items))
}

pub(super) fn runs(db: &Connection, thread: &str) -> R<Value> {
    let mut q=db.prepare("SELECT id,status,started,ended,turn,error FROM runs WHERE thread=? ORDER BY started DESC LIMIT 100").msg()?;
    let rows = q
        .query_map([thread], |row| {
            Ok(json!({
                "runId":row.get::<_,String>(0)?,"status":row.get::<_,String>(1)?,
                "started":row.get::<_,i64>(2)?,"ended":row.get::<_,Option<i64>>(3)?,
                "turnId":row.get::<_,Option<String>>(4)?,"error":row.get::<_,Option<String>>(5)?
            }))
        })
        .msg()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .msg()?;
    Ok(json!(rows))
}

pub(super) fn record(db: &Connection, p: &Value, kind: &str) -> R<()> {
    if let Some(op) = p["operationId"].as_str() {
        if op.is_empty() || op.len() > 128 {
            return Err("Invalid operation identifier.".into());
        }
        if db
            .execute(
                "INSERT OR IGNORE INTO operations VALUES(?,?,?,?)",
                params![op, key(p, "threadId")?, now(), kind],
            )
            .msg()?
            != 1
        {
            return Err(
                "This instruction was already recorded. Check activity before sending again."
                    .into(),
            );
        }
    }
    Ok(())
}

pub(super) fn enqueue(s: &mut Store, p: &Value, paused: bool) -> R<()> {
    let thread = key(p, "threadId")?;
    let tx = s.db.transaction().msg()?;
    let count: i64 = tx
        .query_row(
            "SELECT count(*) FROM queue WHERE thread=?",
            [&thread],
            |r| r.get(0),
        )
        .msg()?;
    if count >= 100 {
        return Err("The queue is full. Remove a pending message.".into());
    }
    record(&tx, p, "queue")?;
    tx.execute("INSERT INTO queue VALUES(?,?,(SELECT coalesce(max(ordering),0)+1 FROM queue),? OR EXISTS(SELECT 1 FROM queue WHERE thread=? AND paused),?)",
        params![uid(),thread,paused,thread,p.to_string()]).msg()?;
    tx.commit().msg()
}

pub(super) fn edit(s: &mut Store, p: &Value) -> R<()> {
    let t = key(p, "threadId")?;
    let op = key(p, "op")?;
    let tx = s.db.transaction().msg()?;
    match op.as_str() {
        "pause" | "resume" => {
            tx.execute(
                "UPDATE queue SET paused=? WHERE thread=?",
                params![op == "pause", t],
            )
            .msg()?;
        }
        _ => {
            let id = key(p, "id")?;
            let order: i64 = tx
                .query_row(
                    "SELECT ordering FROM queue WHERE thread=? AND id=?",
                    params![t, id],
                    |r| r.get(0),
                )
                .optional()
                .msg()?
                .ok_or("This message is no longer queued.")?;
            match op.as_str() {
                "remove" => {
                    tx.execute("DELETE FROM queue WHERE id=?", [id]).msg()?;
                }
                "edit" => {
                    let text = key(p, "text")?;
                    if text.len() > 2 * 1024 * 1024 {
                        return Err("Message exceeds 2 MiB.".into());
                    }
                    tx.execute(
                        "UPDATE queue SET body=json_set(body,'$.text',?) WHERE id=?",
                        params![text, id],
                    )
                    .msg()?;
                }
                "up" | "down" => {
                    let sql = if op == "up" {
                        "SELECT max(ordering) FROM queue WHERE thread=? AND ordering<?"
                    } else {
                        "SELECT min(ordering) FROM queue WHERE thread=? AND ordering>?"
                    };
                    if let Some(next) = tx
                        .query_row(sql, params![t, order], |r| r.get::<_, Option<i64>>(0))
                        .msg()?
                    {
                        for (a, b) in [(order, -1), (next, order), (-1, next)] {
                            tx.execute(
                                "UPDATE queue SET ordering=? WHERE ordering=?",
                                params![b, a],
                            )
                            .msg()?;
                        }
                    }
                }
                _ => return Err("Unknown queue operation.".into()),
            }
        }
    }
    tx.commit().msg()
}

pub(super) fn reserve(s: &mut Store, p: &Value, run: &str, queued: bool) -> R<()> {
    let thread = key(p, "threadId")?;
    let tx = s.db.transaction().msg()?;
    if queued {
        if tx
            .execute(
                "DELETE FROM queue WHERE id=? AND thread=? AND paused=0",
                params![key(p, "id")?, thread],
            )
            .msg()?
            != 1
        {
            return Err("The queue changed.".into());
        }
    } else {
        record(&tx, p, "send")?
    }
    let text = p["text"].as_str().unwrap_or_default();
    let excerpt = text
        .split_whitespace()
        .take(18)
        .collect::<Vec<_>>()
        .join(" ");
    let title = excerpt.chars().take(72).collect::<String>();
    let title = if title.is_empty() {
        "Attached files"
    } else {
        &title
    };
    tx.execute("UPDATE threads SET title=? WHERE id=? AND title='New task' AND NOT EXISTS (SELECT 1 FROM messages WHERE thread_id=? AND role='user')",
        params![title,thread,thread]).msg()?;
    // Keep the intent even if the process stops as soon as the queue advances.
    tx.execute("INSERT INTO messages(id,thread_id,seq,role,text,extra) VALUES(?,?,(SELECT coalesce(max(seq),0)+1 FROM messages WHERE thread_id=?),'user',?,?)",
        params![run,thread,thread,text,json!({"runId":run,"attachments":p["attachments"]}).to_string()]).msg()?;
    tx.execute(
        "INSERT INTO runs(id,thread,started,status) VALUES(?,?,?,'starting')",
        params![run, thread, now()],
    )
    .msg()?;
    tx.execute("UPDATE threads SET status='starting',model=coalesce(?,model),effort=coalesce(?,effort),updated=?,
        extra=json_set(extra,'$.runId',?,'$.turnId',NULL,'$.error',NULL) WHERE id=?",
        params![p["model"].as_str(),p["effort"].as_str(),now(),run,thread]).msg()?;
    tx.commit().msg()
}

pub(super) fn state(
    s: &mut Store,
    thread: &str,
    run: &str,
    turn: Option<&str>,
    status: &str,
    error: Option<&str>,
) -> R<()> {
    let tx = s.db.transaction().msg()?;
    let ended = if matches!(status, "starting" | "running" | "waiting" | "stopping") {
        None
    } else {
        Some(now())
    };
    if tx.execute("UPDATE runs SET status=?,turn=coalesce(?,turn),ended=?,error=? WHERE id=? AND thread=? AND (ended IS NULL OR status='needsReview')",
        params![status,turn,ended,error,run,thread]).msg()?!=1{return Err("The task is no longer active.".into())}
    if tx.execute("UPDATE threads SET status=?, updated=?,extra=json_set(extra,'$.error',?,'$.turnId',coalesce(?,json_extract(extra,'$.turnId'))) WHERE id=? AND json_extract(extra,'$.runId')=?",
        params![status,now(),error,turn,thread,run]).msg()?!=1{return Err("This run has been superseded.".into())}
    if status == "stopping" || ended.is_some() {
        tx.execute(
            "UPDATE decisions SET state='expired' WHERE run=? AND state='pending'",
            [run],
        )
        .msg()?;
        if status != "completed" {
            tx.execute("UPDATE queue SET paused=1 WHERE thread=?", [thread])
                .msg()?;
        }
    }
    tx.commit().msg()
}
