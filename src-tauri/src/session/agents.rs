//! The renderer supplies a local thread ID only. Child IDs, paths and native
//! parent IDs all come from the application and Codex stores.
use super::*;
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    time::Duration,
};

const LIMIT: usize = 200;
const READ_BUDGET: u64 = 64 * 1024 * 1024;

impl Engine {
    pub(super) fn agents_changed(&self, thread: &str) {
        // This does not change the workspace or the transcript.
        if let Some(app) = &self.app {
            let _ = app.emit_to("main", "zero:agents", json!({"threadId": thread}));
        }
    }

    pub(super) async fn agents(&self, t: &str, details: bool) -> R<Value> {
        let thread = self.thread(t).await?;
        let Some(native) = thread["nativeId"].as_str() else {
            return Ok(json!({"agents":[]}));
        };
        let parent = native.to_owned();
        let (turn, live) = {
            let runs = self.live.lock().await;
            let active = runs
                .get(t)
                .filter(|r| r.native == parent && !r.terminal && !r.finishing);
            let live = active
                .into_iter()
                .flat_map(|r| r.agents.values())
                .map(|a| {
                    json!({"id":a["id"],"name":a["name"],"status":a["status"],
                    "model":a["model"],"effort":a["reasoningEffort"],"started":a["started"]})
                })
                .collect::<Vec<_>>();
            (active.and_then(|r| r.turn.clone()), live)
        };
        let home = std::env::var_os("CODEX_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|dir| dir.join(".codex")));
        tokio::task::spawn_blocking(move || {
            let history = home
                .as_deref()
                .and_then(|dir| read_history(dir, &parent, turn.as_deref(), details).ok());
            let missing = history.is_none();
            let mut agents = history.unwrap_or_default();
            let limited = agents.len() > LIMIT;
            agents.truncate(LIMIT);
            for a in live {
                if let Some(old) = agents.iter_mut().find(|old| old["id"] == a["id"]) {
                    if !matches!(
                        old["status"].as_str(),
                        Some("completed" | "stopped" | "failed")
                    ) {
                        old["status"] = a["status"].clone();
                    }
                } else {
                    agents.insert(0, a);
                }
            }
            json!({"agents":agents,"limited":limited,"missing":missing})
        })
        .await
        .msg()
    }
}

fn read_history(
    dir: &Path,
    parent: &str,
    turn: Option<&str>,
    details: bool,
) -> anyhow::Result<Vec<Value>> {
    let dir = dir.canonicalize()?;
    let path = dir.join("state_5.sqlite");
    anyhow::ensure!(path.canonicalize()? == path && path.is_file());
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(75))?;
    let mut stmt = db.prepare(
        "SELECT t.id,t.agent_path,t.agent_nickname,t.agent_role,t.model,t.reasoning_effort,
                t.created_at_ms,t.updated_at_ms,t.rollout_path
         FROM thread_spawn_edges e JOIN threads t ON e.child_thread_id=t.id
         WHERE e.parent_thread_id=? AND t.thread_source='subagent'
         ORDER BY t.created_at_ms DESC LIMIT ?",
    )?;
    let mut rows = stmt.query(params![parent, (LIMIT + 1) as i64])?;
    let mut agents = Vec::new();
    while let Some(r) = rows.next()? {
        let text = |i| r.get::<_, Option<String>>(i);
        let agent = json!({"id":text(0)?,"name":text(1)?,"nickname":text(2)?,"role":text(3)?,
            "model":text(4)?,"effort":text(5)?,"started":r.get::<_,Option<i64>>(6)?,
            "updated":r.get::<_,Option<i64>>(7)?,"status":"unknown"});
        agents.push((agent, text(8)?));
    }
    // Release the read transaction before any history file I/O.
    drop(rows);
    drop(stmt);
    drop(db);
    let mut remaining = READ_BUDGET;
    Ok(agents
        .into_iter()
        .map(|(mut agent, path)| {
            if details {
                if let Some(path) = path {
                    if let Some(info) =
                        outcome(&dir, Path::new(&path), parent, &agent, turn, &mut remaining)
                    {
                        agent.as_object_mut().unwrap().extend(info);
                    }
                }
            }
            agent
        })
        .collect())
}

// Only accept a local rollout owned by this exact child and parent. Forked
// histories contain parent messages, so skip the inherited portion entirely.
fn outcome(
    dir: &Path,
    path: &Path,
    parent: &str,
    agent: &Value,
    turn: Option<&str>,
    budget: &mut u64,
) -> Option<serde_json::Map<String, Value>> {
    let id = agent["id"].as_str()?;
    let path = path.canonicalize().ok()?;
    if !(path.starts_with(dir.join("sessions")) || path.starts_with(dir.join("archived_sessions")))
        || !path
            .file_name()?
            .to_str()?
            .ends_with(&format!("-{id}.jsonl"))
    {
        return None;
    }
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let size = metadata.len();
    if !metadata.is_file() || size > *budget || size > 24 * 1024 * 1024 {
        return None;
    }
    *budget -= size;
    let mut reader = BufReader::new(file.take(size));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    let first: Value = serde_json::from_slice(&line).ok()?;
    let meta = &first["payload"];
    if first["type"] != "session_meta" || meta["id"] != id || meta["parent_thread_id"] != parent {
        return None;
    }
    let inherited = usize::try_from(meta["subagent_history_start_ordinal"].as_u64()?).ok()?;
    let mut result = serde_json::Map::new();
    let mut child_turn = None;
    for _ in 0..inherited {
        if reader.skip_until(b'\n').ok()? == 0 {
            return None;
        }
    }
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            break;
        }
        if !line[..line.len().min(160)]
            .windows(11)
            .any(|b| b == b"\"event_msg\"")
        {
            continue;
        }
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let p = &event["payload"];
        if event["type"] != "event_msg" {
            continue;
        }
        match p["type"].as_str().unwrap_or_default() {
            "task_started" if p["turn_id"] != p["root_turn_id"] => {
                child_turn = Some(p["turn_id"].as_str()?.to_owned());
                result.clear();
                if turn.is_some_and(|t| p["root_turn_id"] == t) {
                    result.insert("status".into(), json!("running"));
                }
            }
            "turn_aborted" | "task_complete"
                if child_turn
                    .as_ref()
                    .is_some_and(|t| p["turn_id"].as_str() == Some(t)) =>
            {
                result.insert(
                    "status".into(),
                    json!(if p["type"] == "turn_aborted" {
                        "stopped"
                    } else {
                        "completed"
                    }),
                );
                if let Some(ms) = p["duration_ms"].as_u64() {
                    result.insert("duration".into(), json!(ms));
                }
                if let Some(text) = p["last_agent_message"].as_str() {
                    let text = text.split("<oai-mem-citation>").next()?.trim();
                    result.insert(
                        "result".into(),
                        json!(text.chars().take(8000).collect::<String>()),
                    );
                }
            }
            _ => {}
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_matching_children_and_explicit_public_results_are_returned() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().canonicalize()?;
        fs::create_dir(home.join("sessions"))?;
        let path = home.join("sessions/rollout-child.jsonl");
        let db = Connection::open(home.join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE thread_spawn_edges(parent_thread_id,child_thread_id);
            CREATE TABLE threads(id,thread_source,agent_path,agent_nickname,agent_role,model,reasoning_effort,
              created_at_ms,updated_at_ms,rollout_path);
            INSERT INTO thread_spawn_edges VALUES('parent','child'),('other','sibling');
            INSERT INTO threads VALUES('sibling','subagent','other','foreign',NULL,NULL,NULL,NULL,NULL,NULL);")?;
        db.execute("INSERT INTO threads VALUES('child','subagent','/root/helper','Ada',NULL,'model','high',1,2,?)",[path.to_string_lossy()])?;
        let source=[
            json!({"type":"session_meta","payload":{"id":"child","parent_thread_id":"parent","subagent_history_start_ordinal":2}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"a","root_turn_id":"b"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"a","last_agent_message":"inherited"}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"child-turn","root_turn_id":"turn"}}),
            json!({"type":"response_item","payload":{"type":"reasoning","text":"private"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"a","last_agent_message":"foreign"}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"child-turn","last_agent_message":"Done.<oai-mem-citation>private","duration_ms":2010}}),
        ].map(|v|v.to_string());
        fs::write(&path, source[..6].join("\n"))?;
        let rows = read_history(&home, "parent", Some("turn"), true)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "running");
        assert!(rows[0]["result"].is_null());
        assert_eq!(
            read_history(&home, "parent", Some("another"), true)?[0]["status"],
            "unknown"
        );
        fs::write(&path, source.join("\n"))?;
        let rows = read_history(&home, "parent", None, true)?;
        assert_eq!(rows[0]["result"], "Done.");
        assert_eq!(rows[0]["duration"], 2010);
        assert_eq!(rows[0]["status"], "completed");
        assert!(read_history(&home, "parent", None, false)?[0]["result"].is_null());
        assert!(read_history(&home, "unrelated", None, true)?.is_empty());
        let outside = home.join("rollout-child.jsonl");
        fs::rename(&path, &outside)?;
        let mut budget = READ_BUDGET;
        assert!(outcome(&home, &outside, "parent", &rows[0], None, &mut budget).is_none());
        fs::rename(&outside, &path)?;
        assert!(outcome(&home, &path, "other", &rows[0], None, &mut budget).is_none());
        let mut empty = 0;
        assert!(outcome(&home, &path, "parent", &rows[0], None, &mut empty).is_none());
        Ok(())
    }
}
