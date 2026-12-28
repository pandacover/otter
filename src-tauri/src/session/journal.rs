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
        CREATE INDEX IF NOT EXISTS active_tool_items ON messages(thread_id)
            WHERE role='tool' AND json_extract(extra,'$.status') IN ('running','inProgress');
        CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY,hash TEXT,at INTEGER);
        CREATE TRIGGER IF NOT EXISTS pause_on_archive AFTER UPDATE OF archived ON threads
        WHEN NEW.archived = 1 BEGIN
            UPDATE queue SET paused=1 WHERE thread=NEW.id;
        END;
        UPDATE queue SET paused=1;
        UPDATE threads SET extra=json_set(json_remove(extra,'$.checkpointPending'),
            '$.checkpointError','Zero closed before checkpoint saving was confirmed. Review changes before restoring files.')
            WHERE json_extract(extra,'$.checkpointPending')=1;
        UPDATE decisions SET state='expired' WHERE state='pending';
        UPDATE runs SET status='needsReview',error='Zero closed before the outcome was saved.' WHERE ended IS NULL;
        UPDATE messages SET extra=json_set(extra,'$.status',
            CASE WHEN EXISTS(SELECT 1 FROM runs WHERE id=json_extract(messages.extra,'$.runId')
                  AND thread=messages.thread_id AND status='stopped') THEN 'interrupted' ELSE 'incomplete' END,
            '$.pending',json('false'))
            WHERE role='tool' AND json_extract(extra,'$.status') IN ('running','inProgress');
        COMMIT;").msg()?;
    orchestration::init(db)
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

fn queued_item(db: &Connection, thread: &str, id: &str) -> R<Value> {
    let body: String = db
        .query_row(
            "SELECT body FROM queue WHERE thread=? AND id=?",
            params![thread, id],
            |r| r.get(0),
        )
        .optional()
        .msg()?
        .ok_or("This message is no longer queued.")?;
    serde_json::from_str(&body).msg()
}

// Remove the exact message and save visible intent before sending it to the
// provider. A dropped reply must never put this message back in automatic delivery.
pub(super) fn take_for_steer(
    s: &mut Store,
    thread: &str,
    id: &str,
    token: &str,
    run: &str,
) -> R<(Value, Value)> {
    let mut item = queued_item(&s.db, thread, id)?;
    let current = s.thread(thread)?;
    if current["archived"] == true
        || item["cwd"] != current["cwd"]
        || permissions::mode(&item) != permissions::mode(&current)
        || (item["plan"] == true) != (current["plan"] == true)
    {
        return Err(
            "Workspace, permission or planning mode changed. Check this task before sending."
                .into(),
        );
    }
    let input = attachments::input(s, &item)?;
    let tx = s.db.transaction().msg()?;
    if tx
        .execute(
            "DELETE FROM queue WHERE id=? AND thread=?",
            params![id, thread],
        )
        .msg()?
        != 1
    {
        return Err("The queue changed.".into());
    }
    tx.execute(
        "INSERT INTO messages(id,thread_id,seq,role,text,extra)
        VALUES(?,?,(SELECT coalesce(max(seq),0)+1 FROM messages WHERE thread_id=?),'user',?,?)",
        params![
            token,
            thread,
            thread,
            item["text"].as_str().unwrap_or_default(),
            json!({"runId":run,"attachments":item["attachments"],"status":"unconfirmed"})
                .to_string()
        ],
    )
    .msg()?;
    item["localSeq"] = json!(tx
        .query_row("SELECT seq FROM messages WHERE id=?", [token], |r| r
            .get::<_, i64>(0))
        .msg()?);
    tx.commit().msg()?;
    Ok((input, item))
}

pub(super) fn edit(s: &mut Store, p: &Value) -> R<()> {
    let t = key(p, "threadId")?;
    let op = key(p, "op")?;
    if op == "resume" && s.thread(&t)?["archived"] == true {
        return Err("Restore the task before resuming its queue.".into());
    }
    let replacement = if op == "replace" {
        if s.thread(&t)?["archived"] == true {
            return Err("Restore this task first.".into());
        }
        let mut item = queued_item(&s.db, &t, &key(p, "id")?)?;
        if item["text"] != p["originalText"] || item["attachments"] != p["originalAttachments"] {
            return Err("This message changed. Reopen the queue.".into());
        }
        item["serviceTier"] = json!(speed::selection(p, &item).msg()?);
        for k in ["text", "attachments", "model", "effort"] {
            item[k] = p[k].clone();
        }
        attachments::input(s, &item)?;
        Some(item.to_string())
    } else {
        None
    };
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
                "replace" => {
                    if tx
                        .execute(
                            "UPDATE queue SET body=? WHERE id=? AND paused=1",
                            params![replacement, id],
                        )
                        .msg()?
                        != 1
                    {
                        return Err("Pause the queue before saving changes.".into());
                    }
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

pub(super) fn unsent(db: &Connection, thread: &str, run: &str) -> R<bool> {
    db.query_row(
        "SELECT dispatched=0 FROM runs WHERE id=? AND thread=? AND status='needsReview'",
        params![run, thread],
        |row| row.get(0),
    )
    .msg()
}

// Only a turn that never crossed the dispatch boundary can reuse its input.
// A dispatched turn may have applied changes even if its reply was lost.
pub(super) fn continuation(db: &Connection, thread: &Value, run: &str) -> R<Value> {
    if thread["runId"] != run
        || !matches!(
            thread["status"].as_str(),
            Some("stopped" | "partial" | "failed")
        )
    {
        return Err("This turn changed. Check the latest activity before resuming.".into());
    }
    let t = key(thread, "id")?;
    let (sent, text, extra) = db
        .query_row(
            "SELECT r.dispatched,m.text,m.extra FROM runs r
             JOIN messages m ON m.id=r.id AND m.thread_id=r.thread AND m.role='user'
             WHERE r.thread=? AND r.id=? AND r.status=? AND r.ended IS NOT NULL",
            params![t, run, thread["status"].as_str()],
            |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .msg()?;
    let meta: Value = serde_json::from_str(&extra).msg()?;
    let mut input = json!({"threadId":t, "mode":"send", "operationId":format!("resume:{run}")});
    if sent {
        key(thread, "nativeId").map_err(|_| "The original Codex conversation is unavailable.")?;
        input["text"] = json!("Continue the interrupted task from where you left off. Check the current workspace and prior tool results first. Preserve completed work and verify uncertain operations before retrying them.");
    } else {
        input["text"] = json!(text);
        input["attachments"] = meta["attachments"].clone();
    }
    if meta["goalOp"].is_string() {
        if sent || meta["goalOp"] == "resume" {
            if thread["goal"]["status"] != "paused" || thread["goal"]["objective"] != text {
                return Err("Review the current goal in Activity before resuming.".into());
            }
            input["goalOp"] = json!("resume");
        } else {
            input["goalOp"] = json!("set");
        }
        input["text"] = json!(text);
        input["tokenBudget"] = meta["tokenBudget"].clone();
    }
    Ok(input)
}

pub(super) fn reserve(s: &mut Store, p: &Value, run: &str, queued: bool) -> R<Value> {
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
    if let Some(job) = p["teamJob"].as_str() {
        orchestration::bind_run(&tx, job, &thread, run)?;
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
    let mut message = json!({"runId":run,"attachments":p["attachments"],"operationId":p["operationId"],"serviceTier":p["serviceTier"]});
    if p["goalOp"].is_string() {
        message["goalOp"] = p["goalOp"].clone();
        message["tokenBudget"] = p["tokenBudget"].clone();
    }
    let seq: i64 = tx.query_row("INSERT INTO messages(id,thread_id,seq,role,text,extra) VALUES(?,?,(SELECT coalesce(max(seq),0)+1 FROM messages WHERE thread_id=?),'user',?,?) RETURNING seq",
        params![run,thread,thread,text,message.to_string()], |row| row.get(0)).msg()?;
    tx.execute(
        "INSERT INTO runs(id,thread,started,status) VALUES(?,?,?,'starting')",
        params![run, thread, now()],
    )
    .msg()?;
    // Advancing the queue must not replace the user's newer model or speed
    // preference with one scoped to a previously queued turn.
    if tx.execute(
        "UPDATE threads SET status='starting',
        model=CASE WHEN ?1 THEN model ELSE coalesce(?2,model) END,
        effort=CASE WHEN ?1 THEN effort ELSE ?3 END,updated=?4,
        extra=json_set(json_remove(extra,'$.checkpointError'),'$.runId',?5,'$.turnId',NULL,'$.error',NULL,
            '$.serviceTier',CASE WHEN ?1 THEN coalesce(json_extract(extra,'$.serviceTier'),'default') ELSE ?6 END)
        WHERE id=?7
        AND coalesce(json_extract(extra,'$.checkpointPending'),0)=0",
        params![
            queued,
            p["model"].as_str(),
            p["effort"].as_str(),
            now(),
            run,
            p["serviceTier"].as_str().unwrap_or("default"),
            thread
        ],
    )
    .msg()? != 1 {
        return Err("Wait for the checkpoint to finish.".into());
    }
    tx.commit().msg()?;
    message["id"] = json!(run);
    message["threadId"] = json!(thread);
    message["role"] = json!("user");
    message["text"] = json!(text);
    message["seq"] = json!(seq);
    Ok(message)
}

pub(super) fn state(
    s: &mut Store,
    thread: &str,
    run: &str,
    turn: Option<&str>,
    status: &str,
    error: Option<&str>,
) -> R<()> {
    save_state(s, thread, run, turn, status, error, false)
}

pub(super) fn save_state(
    s: &mut Store,
    thread: &str,
    run: &str,
    turn: Option<&str>,
    status: &str,
    error: Option<&str>,
    saving: bool,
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
    if ended.is_some() {
        // Record both facts in the same transaction. A restart must never
        // turn a confirmed task result into an invitation to replay it.
        if saving {
            tx.execute("UPDATE threads SET extra=json_set(extra,'$.checkpointPending',json('true')) WHERE id=?", [thread]).msg()?;
        }
        // Reconciliation and interrupted item/completed events can bypass live item cleanup.
        tx.execute(
            "UPDATE messages SET extra=json_set(extra,'$.status',?,'$.pending',json('false'))
                WHERE thread_id=? AND role='tool' AND json_extract(extra,'$.runId')=?
                AND json_extract(extra,'$.status') IN ('inProgress','running','incomplete')",
            params![
                if status == "stopped" {
                    "interrupted"
                } else {
                    "incomplete"
                },
                thread,
                run
            ],
        )
        .msg()?;
    }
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

pub(super) fn settle_checkpoint(
    s: &mut Store,
    thread: &str,
    run: &str,
    failure: Option<&str>,
) -> R<()> {
    let tx = s.db.transaction().msg()?;
    if tx.execute(
        "UPDATE threads SET extra=json_set(json_remove(extra,'$.checkpointPending'),'$.checkpointError',?)
         WHERE id=? AND json_extract(extra,'$.runId')=? AND json_extract(extra,'$.checkpointPending')=1",
        params![failure,thread,run],
    ).msg()? != 1 {
        return Err("Checkpoint no longer belongs to this run.".into());
    }
    if failure.is_some() {
        tx.execute("UPDATE queue SET paused=1 WHERE thread=?", [thread])
            .msg()?;
    }
    tx.commit().msg()
}
