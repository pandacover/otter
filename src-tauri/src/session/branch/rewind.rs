//! Keep the original Codex session untouched. Prepare a verified prefix fork,
//! then swap the binding in the same SQLite transaction that trims the UI.
//! An abandoned fork cannot change either the old transcript or its files.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};

static REWINDS: LazyLock<std::sync::Mutex<HashSet<String>>> = LazyLock::new(Default::default);
const CHANGED: &str = "This task changed. Review the rewind again.";

// Both admission and reservation hold Engine::live while checking this set.
// Don't stall unrelated streams while Codex prepares a fork or Git restores files.
pub(in crate::session) fn rewinding(id: &str) -> bool {
    REWINDS.lock().map_or(true, |set| set.contains(id))
}

pub(in crate::session) fn active() -> bool {
    REWINDS.lock().map_or(true, |set| !set.is_empty())
}

struct Reservation(String);
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut set) = REWINDS.lock() {
            set.remove(&self.0);
        }
    }
}

#[derive(PartialEq)]
struct Plan {
    thread: Value,
    mode: String,
    prompt: Value,
    cutoff: i64,
    retained: Value,
    removed: Vec<String>,
    restore: Vec<String>,
}

impl Plan {
    fn read(s: &Store, p: &Value) -> R<Self> {
        let id = key(p, "threadId")?;
        let mode = key(p, "mode")?;
        let message = key(p, "messageId")?;
        if !matches!(mode.as_str(), "edit" | "editRevert" | "revert") {
            return Err("Unknown rewind mode.".into());
        }
        let thread = s.thread(&id)?;
        if thread["revision"] != p["revision"] {
            return Err("Draft changed. Review it before rewinding.".into());
        }
        if thread["archived"] == true
            || thread["checkpointPending"] == true
            || thread["goal"]["status"] == "active"
            || !matches!(
                thread["status"].as_str(),
                Some("idle" | "completed" | "stopped" | "failed" | "partial")
            )
        {
            return Err(
                "Restore the task and finish any active work or review before rewinding.".into(),
            );
        }
        if s.db.query_row("SELECT EXISTS(SELECT 1 FROM queue WHERE thread=?) OR EXISTS(SELECT 1 FROM runs WHERE thread=? AND ended IS NULL)", params![id,id], |r| r.get::<_,bool>(0)).msg()? {
            return Err("Finish the current run and clear queued prompts before rewinding.".into());
        }
        if thread["permissionLocked"] == true && thread["readOnly"] != true {
            return Err("This task inherits read-only access. Select Read only first.".into());
        }
        if mode != "edit" && (thread["readOnly"] == true || thread["permissionLocked"] == true) {
            return Err(
                "This task is read-only. Edit from here to keep the files unchanged.".into(),
            );
        }
        if mode != "revert" && (thread["draft"] != "" || thread["attachments"] != json!([])) {
            return Err("Stash your current draft before editing an earlier prompt.".into());
        }
        let prompt = prompt(s, &id, &message)?;
        key(&prompt, "turn").map_err(|_| "Codex did not confirm this turn.")?;
        let mut q =
            s.db.prepare(
                "SELECT r.id,m.seq,r.turn,r.status,r.error,r.dispatched
            FROM runs r JOIN messages m ON m.id=r.id AND m.thread_id=r.thread
            WHERE r.thread=? AND r.ended IS NOT NULL ORDER BY m.seq",
            )
            .msg()?;
        let mut rows = q.query([&id]).msg()?;
        let mut retained = Value::Null;
        let mut cutoff = None;
        let mut removed = Vec::new();
        let mut restore = Vec::new();
        let mut found = false;
        while let Some(row) = rows.next().msg()? {
            let run: String = row.get(0).msg()?;
            let turn: Option<String> = row.get(2).msg()?;
            let selected = run == message;
            if found || (selected && mode != "revert") {
                if cutoff.is_none() {
                    cutoff = Some(row.get(1).msg()?);
                }
                if mode != "edit" && (turn.is_some() || row.get::<_, bool>(5).msg()?) {
                    restore.push(run.clone());
                }
                removed.push(run);
            } else {
                retained = json!({"runId":run, "turnId":turn,
                    "status":row.get::<_,String>(3).msg()?, "error":row.get::<_,Option<String>>(4).msg()?});
            }
            found |= selected;
        }
        if !found {
            return Err("Choose the prompt that started this turn. Steering messages are part of that turn.".into());
        }
        let cutoff = cutoff.ok_or("This is already the latest turn.")?;
        Ok(Self {
            thread,
            mode,
            prompt,
            cutoff,
            retained,
            removed,
            restore,
        })
    }

    fn git(&self, token: &str) -> Value {
        json!({"cwd":self.thread["cwd"],"threadId":self.thread["id"],"runIds":self.restore,"token":token})
    }

    // Tie the preview to this exact conversation tail even when no files changed.
    fn token(&self, git: &str) -> String {
        let bound = json!([
            self.thread,
            self.mode,
            self.prompt,
            self.cutoff,
            self.removed,
            git
        ]);
        format!("{:x}:{git}", Sha256::digest(bound.to_string()))
    }

    fn commit(&self, s: &Store, native: Option<String>, through: Option<String>) -> R<Value> {
        let id = key(&self.thread, "id")?;
        let tx = s.db.unchecked_transaction().msg()?;
        if !self.restore.is_empty()
            && tx
                .execute(
                    "UPDATE threads SET extra=json_remove(extra,'$.checkpointPending')
                 WHERE id=? AND json_extract(extra,'$.checkpointPending')=1",
                    [&id],
                )
                .msg()?
                != 1
        {
            return Err(CHANGED.into());
        }
        if s.thread(&id)? != self.thread
            || tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM queue WHERE thread=?)",
                    [&id],
                    |r| r.get::<_, bool>(0),
                )
                .msg()?
        {
            return Err(CHANGED.into());
        }
        let draft = if self.mode == "revert" {
            &self.thread["draft"]
        } else {
            &self.prompt["text"]
        };
        let files = if self.mode == "revert" {
            &self.thread["attachments"]
        } else {
            &self.prompt["attachments"]
        };
        // Keep operation IDs to reject duplicate IPC sends. The FTS delete
        // trigger and foreign-key cascade update search and expired approvals.
        tx.execute(
            "DELETE FROM messages WHERE thread_id=? AND seq>=?",
            params![id, self.cutoff],
        )
        .msg()?;
        if tx
            .execute(
                "DELETE FROM runs WHERE thread=? AND id IN (SELECT value FROM json_each(?))",
                params![id, json!(self.removed).to_string()],
            )
            .msg()?
            != self.removed.len()
        {
            return Err(CHANGED.into());
        }
        // Codex forks preserve dynamic tool registrations, including on cold
        // resume. Keep the binding version so we don't inject a duplicate MCP.
        let mut fields = json!({"runId":self.retained["runId"],"turnId":through,"error":self.retained["error"],
            "goal":null,"goalIntent":null,"usage":null,"checkpointError":null});
        if native.is_none() {
            fields["dynamicToolsVersion"] = Value::Null;
            fields["forkTurnId"] = Value::Null;
        }
        tx.execute(
            "UPDATE threads SET native_id=?,status=?,updated=?,draft=?,attachments=?,
            revision=revision+1,extra=json_patch(extra,?) WHERE id=?",
            params![
                native,
                self.retained["status"].as_str().unwrap_or("idle"),
                now(),
                draft.as_str().unwrap_or_default(),
                files.to_string(),
                fields.to_string(),
                id
            ],
        )
        .msg()?;
        let result = s.thread(&id)?;
        tx.commit().msg()?;
        Ok(result)
    }
}

impl Engine {
    async fn prefix(&self, plan: &Plan) -> R<(Option<String>, Option<String>)> {
        let old = key(&plan.thread, "nativeId")?;
        let turn = key(&plan.prompt, "turn")?;
        let through = if plan.mode == "revert" {
            Some(turn)
        } else {
            self.previous_turn(&old, &turn).await?
        };
        if plan.retained["turnId"]
            .as_str()
            .is_some_and(|v| Some(v) != through.as_deref())
        {
            return Err(
                "Codex history differs from the saved conversation. No messages were removed."
                    .into(),
            );
        }
        let Some(head) = through else {
            return Ok((None, None));
        };
        let (g, account) = self.connect(false).await?;
        permissions::check(&plan.thread, &account)?;
        let mut params = runs::sandbox(&plan.thread);
        params["threadId"] = json!(old);
        params["lastTurnId"] = json!(head);
        params["excludeTurns"] = json!(true);
        let fork = self.client.request(g, "thread/fork", params).await?;
        runs::verify_scope(&fork, &plan.thread)?;
        let new = key(&fork["thread"], "id")?;
        let page = self
            .client
            .request(
                g,
                "thread/turns/list",
                json!({"threadId":new,"limit":1,"sortDirection":"desc","itemsView":"summary"}),
            )
            .await?;
        if old == new || page["data"][0]["id"] != head {
            return Err("Codex could not verify the requested rewind point. The original task is unchanged.".into());
        }
        Ok((Some(new), Some(head)))
    }

    pub(in crate::session) async fn rewind(&self, p: Value) -> R<Value> {
        let id = key(&p, "threadId")?;
        let preview = p["preview"] == true;
        let _reservation = {
            let live = self.live.lock().await;
            if live.contains_key(&id) {
                return Err("Wait for the current turn to finish before rewinding.".into());
            }
            if preview {
                None
            } else {
                if !REWINDS.lock().msg()?.insert(id.clone()) {
                    return Err("This task is already rewinding.".into());
                }
                Some(Reservation(id.clone()))
            }
        };
        let request = p.clone();
        let plan = std::sync::Arc::new(self.db(move |s| Plan::read(s, &request)).await?);
        let files = !plan.restore.is_empty();
        if preview {
            let mut review = if files {
                self.git("rewindPreview", plan.git("")).await?
            } else {
                json!({"paths":[],"deleted":[],"created":[],"excluded":0,"token":""})
            };
            review["turns"] = json!(plan.removed.len());
            review["token"] =
                json!(plan.token(review["token"].as_str().ok_or("Missing file preview.")?));
            return Ok(review);
        }
        let token = key(&p, "token")?;
        let (_, git_token) = token.split_once(':').ok_or(CHANGED)?;
        if token != plan.token(git_token) {
            return Err(CHANGED.into());
        }
        let run = key(&plan.thread, "runId")?;
        self.suggestions.cancel(&id, &run);
        let (native, through) = self.prefix(&plan).await?;
        let _lease = if files {
            let cwd = key(&plan.thread, "cwd")?;
            Some(crate::lease::acquire(Path::new(&cwd))?)
        } else {
            None
        };
        // Reuse the checkpoint barrier for crash recovery. A restart reports an
        // unconfirmed file operation instead of silently replaying a restore.
        let applied = if files {
            let check = plan.clone();
            let request = p.clone();
            self.db(move |s| {
                if Plan::read(s, &request)? != *check {
                    return Err(CHANGED.into());
                }
                s.db.execute("UPDATE threads SET extra=json_set(extra,'$.checkpointPending',json('true')) WHERE id=?", [key(&request, "threadId")?]).msg()?;
                Ok(())
            }).await?;
            self.git("rewindApply", plan.git(git_token)).await
        } else {
            Ok(Value::Null)
        };
        let result = match &applied {
            Ok(_) => {
                let plan = plan.clone();
                self.db(move |s| plan.commit(s, native, through)).await
            }
            Err(error) => Err(error.clone()),
        };
        let output = match result {
            Ok(mut thread) => {
                let saved = applied.unwrap_or_default();
                let cleanup = json!({
                    "cwd":plan.thread["cwd"],"threadId":id,"runIds":plan.removed,
                    "token":saved["token"],"commit":saved["commit"]
                });
                if let Err(error) = self.git("rewindCommit", cleanup).await {
                    if files {
                        thread["checkpointError"] = json!(format!(
                            "Chat restored. Could not remove old checkpoints. {error}"
                        ));
                    }
                }
                Ok(thread)
            }
            Err(mut error) if files => {
                if let Ok(saved) = applied {
                    if saved["recovery"].is_string() {
                        let undo = match saved["token"].as_str() {
                            Some(t) => self.git("rewindUndo", plan.git(t)).await,
                            None => Err("Missing recovery token.".into()),
                        };
                        if let Err(reason) = undo {
                            error = format!(
                                "{error} File recovery needs review. {reason} Backup at {}",
                                saved["recovery"].as_str().unwrap()
                            );
                        }
                    }
                }
                let thread = id.clone();
                let failure = error.clone();
                if let Err(e) = self
                    .db(move |s| journal::settle_checkpoint(s, &thread, &run, Some(&failure)))
                    .await
                {
                    error = format!("{error} Could not clear the checkpoint marker. {e}");
                }
                Err(error)
            }
            Err(error) => Err(error),
        };
        self.changed(&id);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(path: &Path) -> (Store, Value) {
        let mut s = Store::open(path).unwrap();
        journal::init(&s.db).unwrap();
        let project = s.action("project", &json!({"cwd":path})).unwrap();
        let t = s
            .action("create", &json!({"projectId":project["id"]}))
            .unwrap();
        let id = key(&t, "id").unwrap();
        s.db.execute("UPDATE threads SET native_id='source',extra=json_set(extra,'$.dynamicToolsVersion',1) WHERE id=?", [&id])
            .unwrap();
        for run in ["one", "two", "three"] {
            let body = json!({"threadId":id,"text":run,"attachments":[path.join("image.png")],"operationId":run});
            journal::reserve(&mut s, &body, run, false).unwrap();
            s.message(&json!({"id":format!("answer-{run}"),"threadId":id,"role":"assistant","runId":run,"text":format!("answer {run}")})).unwrap();
            journal::state(
                &mut s,
                &id,
                run,
                Some(&format!("turn-{run}")),
                "completed",
                None,
            )
            .unwrap();
        }
        (
            s,
            json!({"threadId":id,"revision":0,"mode":"edit","messageId":"two"}),
        )
    }

    #[test]
    fn revert_keeps_selected_turn_draft_and_search_index_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mut p) = seed(dir.path());
        p["mode"] = json!("editRevert");
        let edit = Plan::read(&s, &p).unwrap();
        assert_eq!(edit.restore, ["two", "three"]);
        s.action(
            "draft",
            &json!({"threadId":p["threadId"],"text":"keep","attachments":[dir.path().join("new.png")],"revision":0}),
        )
        .unwrap();
        assert!(edit.commit(&s, None, None).is_err());
        assert!(Plan::read(&s, &p).is_err());
        p["revision"] = json!(1);
        assert!(Plan::read(&s, &p).is_err());
        p["mode"] = json!("revert");
        let plan = Plan::read(&s, &p).unwrap();
        assert_eq!(plan.restore, ["three"]);
        s.db.execute(
            "UPDATE threads SET extra=json_set(extra,'$.checkpointPending',json('true'))",
            [],
        )
        .unwrap();
        let t = plan
            .commit(&s, Some("fork".into()), Some("turn-two".into()))
            .unwrap();
        assert_eq!(t["id"], p["threadId"]);
        assert_eq!(t["draft"], "keep");
        assert_eq!(t["attachments"], json!([dir.path().join("new.png")]));
        assert_eq!(t["runId"], "two");
        assert_eq!(t["revision"], 2);
        assert!(t["checkpointPending"].is_null());
        assert_eq!(
            s.db.query_row(
                "SELECT count(*) FROM message_index WHERE message_index MATCH 'three'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            4
        );
        assert!(Plan::read(
            &s,
            &json!({"revision":2,"mode":"revert","messageId":"two","threadId":p["threadId"]})
        )
        .is_err());
    }

    #[test]
    fn first_edit_resets_binding_and_rejects_stale_or_unsafe_requests() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mut p) = seed(dir.path());
        let id = key(&p, "threadId").unwrap();
        p["messageId"] = json!("one");
        let plan = Plan::read(&s, &p).unwrap();
        assert!(plan.restore.is_empty());
        s.db.execute("UPDATE threads SET read_only=1", []).unwrap();
        assert!(plan.commit(&s, None, None).is_err());
        p["mode"] = json!("editRevert");
        assert!(Plan::read(&s, &p).is_err());
        p["mode"] = json!("edit");
        let plan = Plan::read(&s, &p).unwrap();
        s.db.execute(
            "INSERT INTO queue(id,thread,ordering,paused,body) VALUES('later',?,1,1,'{}')",
            [&id],
        )
        .unwrap();
        assert!(Plan::read(&s, &p).is_err());
        assert!(plan.commit(&s, None, None).is_err());
        s.db.execute("DELETE FROM queue", []).unwrap();
        let t = plan.commit(&s, None, None).unwrap();
        assert_eq!(t["draft"], "one");
        assert_eq!(t["status"], "idle");
        assert!(t["nativeId"].is_null() && t["runId"].is_null());
        assert!(t["turnId"].is_null() && t["dynamicToolsVersion"].is_null());
        assert!(journal::reserve(
            &mut s,
            &json!({"threadId":id,"operationId":"one"}),
            "repeat",
            false
        )
        .is_err());
    }

    #[tokio::test]
    async fn edit_validates_provider_prefix_and_preserves_thread_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mut p) = seed(dir.path());
        let (writer, mut jobs) = mpsc::channel::<Job>(8);
        let (events, _rx) = mpsc::channel(8);
        let (advance, _) = mpsc::unbounded_channel();
        let engine = Engine {
            app: None,
            dir: dir.path().into(),
            writer,
            open_error: OnceLock::new(),
            client: Client::with_fixture(
                events,
                r#"
            while ($line=[Console]::ReadLine()) {
                $r=$line|ConvertFrom-Json
                switch($r.method) {
                    'initialize' {$v=@{userAgent='zero/0.179.0 (Windows)'}}
                    'initialized' {continue}
                    'account/read' {$v=@{account=@{type='apiKey'}}}
                    'thread/turns/list' {
                        if ($r.params.threadId -eq 'source') {$v=@{data=@(@{id='turn-three'},@{id='turn-two'},@{id='turn-one'})}}
                        else {$v=@{data=@(@{id='turn-one'})}}
                    }
                    'thread/fork' {
                        if ($r.params.lastTurnId -ne 'turn-one' -or $r.params.threadId -ne 'source') {exit 1}
                        $v=@{thread=@{id='prefix'};cwd=$r.params.cwd;approvalPolicy='on-request';approvalsReviewer='user';sandbox=@{type='workspaceWrite'}}
                    }
                    default {$v=@{data=@()}}
                }
                if($r.id -ne $null){[Console]::WriteLine((@{id=$r.id;result=$v}|ConvertTo-Json -Depth 8 -Compress))}
            }
            "#,
            ),
            suggestions: Default::default(),
            identity: Mutex::new(json!({})),
            connection: Mutex::new(()),
            generation: AtomicU64::new(0),
            live: Mutex::new(HashMap::new()),
            count: AtomicUsize::new(0),
            seq: AtomicU64::new(0),
            advance,
        };
        let worker = tokio::spawn(async move {
            while let Some(job) = jobs.recv().await {
                job(&mut s)
            }
        });
        p["preview"] = json!(true);
        let preview = engine.rewind(p.clone()).await.unwrap();
        assert_eq!(preview["turns"], 2);
        p["preview"] = json!(false);
        p["token"] = json!("tampered");
        assert!(engine.rewind(p.clone()).await.is_err());
        p["token"] = preview["token"].clone();
        let t = engine.rewind(p.clone()).await.unwrap();
        assert_eq!(t["id"], p["threadId"]);
        assert_eq!(t["nativeId"], "prefix");
        assert_eq!(t["dynamicToolsVersion"], 1);
        assert_eq!(t["draft"], "two");
        assert_eq!(t["attachments"], json!([dir.path().join("image.png")]));
        assert_eq!(t["turnId"], "turn-one");
        assert_eq!(t["runId"], "one");
        assert_eq!(
            engine
                .store("runs", p.clone())
                .await
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(engine.rewind(p).await.is_err());
        engine.client.shutdown();
        worker.abort();
        let _ = worker.await;
    }

    #[test]
    fn interrupted_restore_preserves_history_and_requires_a_new_preview() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, mut p) = seed(dir.path());
        p["mode"] = json!("editRevert");
        let id = key(&p, "threadId").unwrap();
        let plan = Plan::read(&s, &p).unwrap();
        let mark = "UPDATE threads SET extra=json_set(extra,'$.checkpointPending',json('true')) WHERE id=?";
        s.db.execute(mark, [&id]).unwrap();
        assert!(Plan::read(&s, &p).is_err());
        journal::settle_checkpoint(&mut s, &id, "three", Some("Restore interrupted")).unwrap();
        assert!(s.thread(&id).unwrap()["checkpointPending"].is_null());
        s.db.execute(mark, [&id]).unwrap();
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        journal::init(&s.db).unwrap();
        let t = s.thread(&id).unwrap();
        assert_eq!(t["nativeId"], "source");
        assert_eq!(t["runId"], "three");
        assert!(t["checkpointPending"].is_null() && t["checkpointError"].is_string());
        assert_ne!(Plan::read(&s, &p).unwrap().token("git"), plan.token("git"));
        assert!(plan.commit(&s, None, None).is_err());
    }
}
