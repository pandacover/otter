//! Fork a task or rewind its existing local conversation.
use super::*;

mod rewind;
pub(super) use rewind::{active, rewinding};

fn prompt(s: &Store, thread: &str, message: &str) -> R<Value> {
    s.db.query_row("SELECT m.text,json_extract(m.extra,'$.attachments'),r.turn
        FROM messages m JOIN runs r ON m.thread_id=r.thread AND json_extract(m.extra,'$.runId')=r.id
        WHERE m.thread_id=? AND m.id=? AND m.role='user' AND r.ended IS NOT NULL",
        params![thread,message], |row| {
            let paths:Option<String> = row.get(1)?;
            Ok(json!({"text":row.get::<_,String>(0)?,
                "attachments": paths.and_then(|v|serde_json::from_str::<Value>(&v).ok()).unwrap_or(json!([])),
                "turn":row.get::<_,Option<String>>(2)?}))
        }).map_err(|_|"This message has no confirmed run to branch from.".to_owned())
}

impl Engine {
    // A fork point is inclusive. Resolve the preceding native turn for an edit,
    // including any context inherited before Zero started recording the child.
    async fn previous_turn(&self, native: &str, target: &str) -> R<Option<String>> {
        let g = self.client.connect().await?;
        let mut cursor = Value::Null;
        let mut found = false;
        let mut seen = std::collections::HashSet::new();
        loop {
            let page = self.client.request(g,"thread/turns/list",
                json!({"threadId":native,"limit":100,"cursor":cursor,"sortDirection":"desc","itemsView":"summary"})).await?;
            for turn in page["data"]
                .as_array()
                .ok_or("Invalid Codex turn history.")?
            {
                let id = key(turn, "id")?;
                if found {
                    return Ok(Some(id));
                }
                found = id == target;
            }
            let Some(next) = page["nextCursor"].as_str() else {
                break;
            };
            if !seen.insert(next.to_owned()) {
                return Err("Codex repeated the history cursor.".into());
            }
            cursor = json!(next);
        }
        if found {
            Ok(None)
        } else {
            Err("Codex could not locate this turn. The original task is unchanged.".into())
        }
    }

    pub(super) async fn branch_at(&self, p: Value) -> R<Value> {
        let t = key(&p, "threadId")?;
        let message = key(&p, "messageId")?;
        let editing = p["edit"] == true;
        let thread = self.thread(&t).await?;
        let original = self.db(move |s| prompt(s, &t, &message)).await?;
        let turn =
            key(&original, "turn").map_err(|_| "Codex did not confirm a turn for this message.")?;
        let through = if editing {
            self.previous_turn(&key(&thread, "nativeId")?, &turn)
                .await?
        } else {
            Some(turn)
        };
        let prefix = if editing { "Edit" } else { "Fork" };
        let title = format!(
            "{prefix} · {}",
            key(&thread, "title")?.chars().take(230).collect::<String>()
        );
        let options = json!({"title":title,"readOnly":thread["readOnly"]==true || thread["permissionLocked"]==true});
        let linked = self
            .link(&thread, &options, through.is_some(), through.as_deref())
            .await?;
        if !editing {
            return Ok(linked);
        }
        let result = self
            .store(
                "draft",
                json!({"threadId":linked["id"], "revision":linked["revision"],
            "text":original["text"],"attachments":original["attachments"]}),
            )
            .await?;
        self.changed("");
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fork_returns_its_persisted_boundary_and_tool_registration() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let project = store.action("project", &json!({"cwd":dir.path()})).unwrap();
        let mut params =
            json!({"projectId":project["id"], "forkTurnId":"turn", "dynamicToolsVersion":1});
        let parent = store.action("create", &params).unwrap();
        assert!(parent["forkTurnId"].is_null() && parent["dynamicToolsVersion"].is_null());
        params["parentId"] = parent["id"].clone();
        params["nativeId"] = json!("child-native");
        let linked = store.action("createLinked", &params).unwrap();
        assert_eq!(linked["forkTurnId"], "turn");
        assert_eq!(linked["dynamicToolsVersion"], 1);
        assert_eq!(store.thread(&key(&linked, "id").unwrap()).unwrap(), linked);
    }

    #[test]
    fn prompt_is_bound_to_the_confirmed_run_and_thread() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        journal::init(&s.db).unwrap();
        let project = s.action("project", &json!({"cwd":dir.path()})).unwrap();
        let t = s
            .action("create", &json!({"projectId":project["id"]}))
            .unwrap();
        let id = key(&t, "id").unwrap();
        journal::reserve(
            &mut s,
            &json!({"threadId":id,"text":"keep me","attachments":["image.png"]}),
            "r",
            false,
        )
        .unwrap();
        assert!(prompt(&s, &id, "r").is_err());
        journal::state(&mut s, &id, "r", Some("turn1"), "completed", None).unwrap();
        assert_eq!(
            prompt(&s, &id, "r").unwrap(),
            json!({"turn":"turn1","text":"keep me","attachments":["image.png"]})
        );
        assert!(prompt(&s, "different", "r").is_err());
    }
}
