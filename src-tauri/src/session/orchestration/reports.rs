//! Expose only the shared conversation, never drafts, tool output or raw message metadata.
use super::*;

pub(super) fn read(s: &Store, thread: &str, p: &Value) -> R<Value> {
    let before = p["before"].as_i64().unwrap_or(i64::MAX);
    let limit = p["limit"].as_i64().unwrap_or(10).clamp(1, 20);
    let query = p["query"].as_str().unwrap_or_default();
    if before < 1 || query.len() > 256 || query.contains('\0') {
        return Err("Use a positive before cursor and a query up to 256 bytes.".into());
    }
    // Start the excerpt near the literal match, including punctuation such as file paths.
    let mut stmt =
        s.db.prepare_cached(
            "SELECT seq,role,json_extract(extra,'$.runId'),
                substr(text,max(1,instr(text,?3)-128),2048),
                length(text)>2048 OR coalesce(json_extract(extra,'$.truncated'),0)
         FROM messages WHERE thread_id=?1 AND seq<?2 AND role IN ('user','assistant')
         AND (?3='' OR instr(text,?3)>0) ORDER BY seq DESC LIMIT ?4",
        )
        .msg()?;
    let mut rows = stmt
        .query(params![thread, before, query, limit + 1])
        .msg()?;
    let mut messages: Vec<Value> = Vec::new();
    let mut bytes = 0;
    let mut next = Value::Null;
    while let Some(row) = rows.next().msg()? {
        let message = json!({
            "seq":row.get::<_,i64>(0).msg()?,
            "role":row.get::<_,String>(1).msg()?,
            "runId":row.get::<_,Option<String>>(2).msg()?,
            "text":row.get::<_,String>(3).msg()?,
            "truncated":row.get::<_,bool>(4).msg()?,
        });
        bytes += message.to_string().len();
        if messages.len() >= limit as usize || bytes > 32 * 1024 {
            if let Some(oldest) = messages.last() {
                next = oldest["seq"].clone();
            }
            break;
        }
        messages.push(message);
    }
    messages.reverse();
    Ok(json!({"threadId":thread,"messages":messages,"nextBefore":next}))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    summary: String,
    #[serde(default)]
    artifacts: Vec<String>,
    #[serde(default)]
    blockers: Vec<String>,
}

fn parse(text: &str) -> Option<Handoff> {
    let body = text.trim_end().strip_suffix("```")?.trim_end();
    let (prefix, json) = body.rsplit_once("```zero-handoff")?;
    if (!prefix.is_empty() && !prefix.ends_with('\n'))
        || !json.starts_with(['\n', '\r'])
        || json.len() > 16384
    {
        return None;
    }
    let report: Handoff = serde_json::from_str(json).ok()?;
    if report.summary.trim().is_empty() || report.summary.len() > 4096 {
        return None;
    }
    for items in [&report.artifacts, &report.blockers] {
        if items.len() > 8 || items.iter().any(|v| v.trim().is_empty() || v.len() > 256) {
            return None;
        }
    }
    Some(report)
}

pub(super) fn result(s: &Store, thread: &str, run: &str) -> R<Value> {
    let status: String =
        s.db.query_row(
            "SELECT status FROM runs WHERE thread=? AND id=?",
            params![thread, run],
            |r| r.get(0),
        )
        .msg()?;
    // Never promote an interrupted turn's progress update to a completed handoff.
    let mut text = String::new();
    if status == "completed" {
        text =
            s.db.query_row(
                "SELECT coalesce((SELECT text FROM messages
                WHERE thread_id=? AND role='assistant' AND json_extract(extra,'$.runId')=?
                AND coalesce(json_extract(extra,'$.status'),'completed')='completed'
                ORDER BY seq DESC LIMIT 1),'')",
                params![thread, run],
                |r| r.get(0),
            )
            .msg()?;
    }
    let mut truncated = false;
    let report = parse(&text).unwrap_or_else(|| {
        if text.len() > 4096 {
            truncated = true;
            text.truncate(text.floor_char_boundary(4096));
        }
        Handoff {
            summary: text,
            artifacts: vec![],
            blockers: vec![],
        }
    });
    Ok(json!({
        "threadId":thread, "runId":run, "status":status, "summary":report.summary,
        "artifacts":report.artifacts, "blockers":report.blockers, "truncated":truncated
    }))
}

#[test]
fn handoff_is_bound_to_the_completed_run_and_its_last_reply() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    super::super::journal::init(&store.db).unwrap();
    let project = store
        .action("project", &json!({"scratch":true,"name":"Test"}))
        .unwrap();
    let task = store
        .action("create", &json!({"projectId":project["id"]}))
        .unwrap();
    let thread = task["id"].as_str().unwrap();
    store.message(&json!({"threadId":thread,"id":"progress","runId":"first","role":"assistant","text":"Working"})).unwrap();
    for (run, status, text) in [
        (
            "first",
            "completed",
            "Done.\n```zero-handoff\n{\"summary\":\"OK\",\"artifacts\":[\"src/file\"]}\n```",
        ),
        ("later", "failed", "Not the handoff"),
    ] {
        store
            .db
            .execute(
                "INSERT INTO runs(id,thread,status) VALUES(?,?,?)",
                params![run, thread, status],
            )
            .unwrap();
        store
            .message(
                &json!({"threadId":thread,"id":run,"runId":run,"role":"assistant","text":text}),
            )
            .unwrap();
    }
    let report = result(&store, thread, "first").unwrap();
    assert_eq!(report["summary"], "OK");
    assert_eq!(report["artifacts"], json!(["src/file"]));
    assert_eq!(result(&store, thread, "later").unwrap()["summary"], "");
    assert!(result(&store, "wrong-thread", "first").is_err());
}
