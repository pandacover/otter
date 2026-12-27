use super::*;

fn message_row(row: &Row<'_>, compact: bool, timeline: bool) -> rusqlite::Result<Value> {
    let mut value = decode(row, "extra")?;
    value["id"] = row.get::<_, String>("id")?.into();
    value["threadId"] = row.get::<_, String>("thread_id")?.into();
    value["seq"] = row.get::<_, i64>("seq")?.into();
    value["role"] = row.get::<_, String>("role")?.into();
    // Item completion alone does not mean that the containing turn succeeded.
    // Include terminal outcomes for older turns without a second history call.
    if compact {
        if let Some(status) = row.get::<_, Option<String>>("run_status")? {
            value["runStatus"] = status.into();
            value["runStarted"] = row.get::<_, Option<i64>>("run_started")?.into();
            value["runEnded"] = row.get::<_, Option<i64>>("run_ended")?.into();
        }
    }
    // Keep command titles, status and search intact. Large completed output
    // only crosses the bridge when the corresponding disclosure opens.
    if compact
        && value["role"] == "tool"
        && (value["command"].is_string() || value["toolLabel"].is_string())
        && matches!(value["status"].as_str(), Some("completed" | "failed"))
        && ((timeline && value["runStatus"] == "completed")
            || row.get_ref("text")?.as_bytes()?.len() > 2048)
    {
        value["deferred"] = true.into();
        value["text"] = "".into();
    } else {
        value["text"] = row.get::<_, String>("text")?.into();
    }
    Ok(value)
}

impl Store {
    pub(super) fn store_message(&mut self, msg: &Value) -> Result<Value> {
        let id = key(msg, "id")?;
        let thread = key(msg, "threadId")?;
        let role = key(msg, "role")?;
        let text = msg["text"].as_str().context("Message text required.")?;
        let extra: serde_json::Map<_, _> = msg
            .as_object()
            .context("Invalid message.")?
            .iter()
            .filter(|(name, _)| {
                !matches!(name.as_str(), "threadId" | "role" | "id" | "text" | "seq")
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let save = self.db.savepoint()?;
        // Preserve order on partial updates. Never let an item ID from a
        // different thread overwrite the original, even on a late event.
        let seq: i64 = save
            .query_row(
                "INSERT INTO messages(id,thread_id,seq,role,text,extra)
            VALUES(?1,?2,(SELECT coalesce(max(seq),0)+1 FROM messages WHERE thread_id=?2),?3,?4,?5)
            ON CONFLICT(id) DO UPDATE SET text=excluded.text,extra=excluded.extra,role=excluded.role
            WHERE messages.thread_id=excluded.thread_id RETURNING seq",
                params![id, thread, role, text, Value::Object(extra).to_string()],
                |row| row.get(0),
            )
            .optional()?
            .context("Message ID already belongs to another thread.")?;
        save.execute(
            "UPDATE threads SET updated=? WHERE id=?",
            params![now(), thread],
        )?;
        save.commit()?;
        let mut saved = msg.clone();
        saved["seq"] = seq.into();
        Ok(saved)
    }

    pub(super) fn history(&self, p: &Value) -> Result<Value> {
        let id = key(p, "threadId")?;
        let limit = p["limit"].as_i64().unwrap_or(50).clamp(1, 200);
        let before = if let Some(target) = p["around"].as_i64() {
            ensure!(target > 0, "Choose a valid message.");
            target.saturating_add((limit - 1) / 2 + 1).max(limit + 1)
        } else {
            p["before"].as_i64().unwrap_or(i64::MAX)
        };
        let compact = p["compactTools"] == true;
        // Long completed turns can have hundreds of invisible tool calls.
        // Count those against the memory bound, not the visible page size.
        // Exact row requests and search anchors retain their original cursors.
        let timeline = compact && p["timeline"] == true && p["around"].is_null();
        let cap = if timeline {
            (limit * 12).min(800)
        } else {
            limit
        };
        let mut statement = self.db.prepare_cached(if compact {
            "SELECT m.*, r.status AS run_status, r.started AS run_started, r.ended AS run_ended FROM messages m
             LEFT JOIN runs r ON r.id=json_extract(m.extra,'$.runId') AND r.thread=m.thread_id
             WHERE m.thread_id=? AND m.seq<? ORDER BY m.seq DESC LIMIT ?"
        } else {
            "SELECT * FROM messages WHERE thread_id=? AND seq<? ORDER BY seq DESC LIMIT ?"
        })?;
        let mut rows = statement.query(params![id, before, cap + 1])?;
        let mut page = Vec::new();
        let (mut visible, mut prompts, mut bytes) = (0, 0, 0);
        while page.len() < cap as usize && visible < limit {
            let Some(row) = rows.next()? else { break };
            let item = message_row(row, compact, timeline)?;
            if item["role"] != "tool" || item["runStatus"] != "completed" {
                visible += 1;
            }
            if item["role"] == "user" {
                prompts += 1;
            }
            if timeline {
                bytes += row.get_ref("extra")?.as_bytes()?.len()
                    + item["text"].as_str().map_or(0, str::len);
            }
            page.push(item);
            if timeline
                && (bytes >= 2 * 1024 * 1024 || (prompts >= 6 && page.len() >= limit as usize))
            {
                break;
            }
        }
        let more = rows.next()?.is_some();
        page.reverse();
        let mut result = json!({"hasMore":more});
        result["messages"] = Value::Array(page);
        Ok(result)
    }

    pub(super) fn search(&self, p: &Value) -> Result<Value> {
        let query = p["query"].as_str().unwrap_or_default().trim();
        if query.is_empty() {
            return Ok(json!([]));
        }
        ensure!(
            query.len() <= 1024 && !query.contains('\0'),
            "Use a shorter search term."
        );
        // SQLite lower() is ASCII-only. Fold project and thread names in Rust
        // for Unicode matching. Message bodies are searched only via FTS.
        let folded = query.to_lowercase();
        let mut results = Vec::new();
        let mut names = self
            .db
            .prepare_cached("SELECT id,name FROM projects ORDER BY updated DESC")?;
        let mut projects = names.query([])?;
        while let Some(row) = projects.next()? {
            let name: String = row.get(1)?;
            if name.to_lowercase().contains(&folded) {
                results.push(json!({"projectId":row.get::<_,String>(0)?,"title":name}));
                if results.len() == 10 {
                    break;
                }
            }
        }
        let mut names = self.db.prepare_cached(
            "SELECT id,project_id,title,archived FROM threads ORDER BY updated DESC",
        )?;
        let mut threads = names.query([])?;
        while let Some(row) = threads.next()? {
            let name: String = row.get(2)?;
            if name.to_lowercase().contains(&folded) {
                results.push(
                    json!({"threadId":row.get::<_,String>(0)?,"projectId":row.get::<_,String>(1)?,
                    "title":name,"archived":row.get::<_,bool>(3)?}),
                );
                if results.len() == 25 {
                    break;
                }
            }
        }
        if query.chars().any(char::is_alphanumeric) {
            // Quote input as a single literal phrase. Only its final token is
            // a prefix, enabling incremental search without exposing FTS syntax.
            let phrase = format!("\"{}\"*", query.replace('"', "\"\""));
            let mut q = self.db.prepare_cached(
                "SELECT m.thread_id,t.project_id,t.title,t.archived,m.seq,
                    snippet(message_index,0,'','','…',24)
                 FROM message_index JOIN messages m ON m.rowid=message_index.rowid
                    JOIN threads t ON t.id=m.thread_id
                 WHERE message_index MATCH ? ORDER BY message_index.rowid DESC LIMIT 40",
            )?;
            let mut rows = q.query([phrase])?;
            while let Some(row) = rows.next()? {
                let text: String = row.get(5)?;
                results.push(
                    json!({"threadId":row.get::<_,String>(0)?,"projectId":row.get::<_,String>(1)?,
                    "title":row.get::<_,String>(2)?,"archived":row.get::<_,bool>(3)?,
                    "seq":row.get::<_,i64>(4)?,"text":text.chars().take(512).collect::<String>()}),
                );
            }
        }
        Ok(Value::Array(results))
    }
}
