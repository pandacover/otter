use super::*;

impl Run {
    pub(super) fn checkpoint_params(&self) -> Value {
        json!({"threadId":self.thread,"cwd":self.cwd,"runId":self.id})
    }
    pub(super) fn status(&self) -> &'static str {
        if self.stopping {
            "stopping"
        } else if !self.requests.is_empty() {
            "waiting"
        } else if self.turn.is_some() {
            "running"
        } else {
            "starting"
        }
    }
    pub(super) async fn save(&self, e: &Engine) -> R<()> {
        let (t, r, id, status) = (
            self.thread.clone(),
            self.id.clone(),
            self.turn.clone(),
            self.status(),
        );
        e.db(move |s| journal::state(s, &t, &r, id.as_deref(), status, None))
            .await?;
        e.changed(&self.thread);
        Ok(())
    }
    pub(super) fn bind(&mut self, id: &str) -> bool {
        if !self.dispatched || self.finishing || self.terminal || id.is_empty() {
            return false;
        }
        self.turn.get_or_insert_with(|| id.to_owned()) == id
    }
}
fn options(thread: &Value, p: &mut Value) {
    for key in ["model", "effort"] {
        if p[key].as_str().unwrap_or_default().is_empty() {
            p[key] = thread[key].clone()
        }
    }
    if p["attachments"].is_null() {
        p["attachments"] = json!([])
    }
}

pub(super) fn validate(p: &Value, identity: &Value) -> R<()> {
    if identity["account"].is_null() {
        return Err("Sign in to Codex before sending.".into());
    }
    if let Some(models) = identity["models"].as_array().filter(|m| !m.is_empty()) {
        let model = models
            .iter()
            .find(|m| {
                if p["model"].is_string() {
                    m["model"] == p["model"]
                } else {
                    m["isDefault"] == true
                }
            })
            .ok_or("This model is unavailable. Select a different model.")?;
        if p["effort"].is_string()
            && !model["supportedReasoningEfforts"]
                .as_array()
                .is_some_and(|opts| opts.iter().any(|o| o["reasoningEffort"] == p["effort"]))
        {
            return Err("Choose a supported reasoning effort for this model.".into());
        }
    }
    Ok(())
}
pub(super) fn sandbox(thread: &Value) -> Value {
    let ro = thread["readOnly"] == true;
    json!({"cwd":thread["cwd"],"sandbox":if ro{"read-only"}else{"workspace-write"},
        "approvalPolicy":"on-request","approvalsReviewer":"user","model":thread["model"]})
}

pub(super) fn verify_scope(session: &Value, thread: &Value) -> R<()> {
    let ro = thread["readOnly"] == true;
    let policy = &session["sandbox"];
    if !(policy["type"] == "readOnly" || (!ro && policy["type"] == "workspaceWrite"))
        || session["approvalsReviewer"] != "user"
        || !(matches!(
            session["approvalPolicy"].as_str(),
            Some("on-request" | "never" | "untrusted")
        ) || session["approvalPolicy"]["granular"].is_object())
    {
        return Err("Codex did not confirm the requested sandbox and approval settings.".into());
    }
    let expected = PathBuf::from(key(thread, "cwd")?).canonicalize().msg()?;
    let actual = PathBuf::from(key(session, "cwd")?).canonicalize().msg()?;
    if expected != actual {
        return Err(
            "Codex selected a different workspace. Check the folder before sending.".into(),
        );
    }
    Ok(())
}

impl Engine {
    pub(super) async fn send(&'static self, mut p: Value, queued: bool) -> R<Value> {
        let t = key(&p, "threadId")?;
        let mut live = self.live.lock().await;
        let thread = self.thread(&t).await?;
        if queued {
            if live.contains_key(&t) {
                return Ok(Value::Null);
            }
            let id = t.clone();
            p = self.db(move |s| journal::list(&s.db, Some(&id))).await?[0].clone();
            if p.is_null() || p["paused"] == true {
                return Ok(Value::Null);
            }
        } else if !p["revision"].is_null() && p["revision"] != thread["revision"] {
            return Err("Draft changed. Review it before sending.".into());
        }
        if !queued {
            p = json!({"threadId":t,"text":p["text"],"attachments":p["attachments"],"model":p["model"],"effort":p["effort"],
                "mode":p["mode"],"goalOp":p["goalOp"],"tokenBudget":p["tokenBudget"],"operationId":p["operationId"],"cwd":thread["cwd"],"readOnly":thread["readOnly"]});
        }
        options(&thread, &mut p);
        if !queued && p["mode"] == "queue" {
            let paused = live.get(&t).is_none_or(|r| r.stopping || r.finishing);
            self.db(move |s| {
                attachments::input(s, &p)?;
                journal::enqueue(s, &p, paused)
            })
            .await?;
            self.changed(&t);
            return Ok(json!({"queued":true}));
        }
        if live.contains_key(&t) {
            return Err("This task is active. Steer it or queue the message.".into());
        }
        if thread["goal"]["status"] == "active" {
            return Err("Pause or clear the existing goal before starting another run.".into());
        }
        if thread["status"] == "needsReview" {
            return Err("Review the previous run before sending.".into());
        }
        if queued && (p["cwd"] != thread["cwd"] || p["readOnly"] != thread["readOnly"]) {
            return Err(
                "Workspace or permissions changed. Recreate this queued instruction.".into(),
            );
        }
        let run = uid();
        let read_only = thread["readOnly"] == true;
        let cwd = key(&thread, "cwd")?;
        let (body, r, c, n) = (p.clone(), run.clone(), cwd.clone(), live.len());
        let lease = self
            .db(move |s| {
                let max =
                    s.db.query_row(
                        "SELECT concurrency FROM session_settings WHERE id=1",
                        [],
                        |r| r.get::<_, i64>(0),
                    )
                    .msg()?;
                if n as i64 >= max {
                    return Err("Concurrency limit reached. Wait for another run to finish.".into());
                }
                let path = Path::new(&c);
                if !path.is_dir() {
                    return Err("Workspace missing. Update the project folder.".into());
                }
                let resolved = path.canonicalize().msg()?;
                let normal = resolved.to_string_lossy();
                if !normal.trim_start_matches(r"\\?\").eq_ignore_ascii_case(&c)
                    && !normal.eq_ignore_ascii_case(&c)
                {
                    return Err("Workspace location changed. Reselect this folder.".into());
                }
                let lease = if read_only {
                    None
                } else {
                    Some(crate::lease::acquire(path)?)
                };
                attachments::input(s, &body)?;
                journal::reserve(s, &body, &r, queued)?;
                Ok(lease)
            })
            .await?;
        let native = thread["nativeId"].as_str().unwrap_or_default().to_owned();
        let goal = p["goalOp"].is_string();
        live.insert(
            t.clone(),
            Run {
                id: run.clone(),
                thread: t.clone(),
                cwd,
                read_only,
                _lease: lease,
                generation: 0,
                native,
                turn: None,
                stopping: false,
                dispatched: false,
                checkpoint: false,
                terminal: false,
                finishing: false,
                requests: HashMap::new(),
                items: HashMap::new(),
                goal,
            },
        );
        self.count.fetch_add(1, Ordering::Release);
        drop(live);
        self.changed(&t);
        // The actual dispatch outlives cancellation of the Tauri command.
        tauri::async_runtime::spawn(async move {
            let result = self.start(&t, &run, p).await;
            if let Err(ref err) = result {
                let state = {
                    let live = self.live.lock().await;
                    let Some(r) = live.get(&t).filter(|r| r.id == run && !r.terminal) else {
                        return result;
                    };
                    if r.stopping && !r.dispatched {
                        "stopped"
                    } else if r.dispatched
                        && !err.starts_with("Codex rejected")
                        && !err.starts_with("Codex unavailable")
                    {
                        "needsReview"
                    } else {
                        "failed"
                    }
                };
                self.finish(&t, &run, state, Some(err.clone())).await?;
            }
            result
        })
        .await
        .msg()?
    }

    async fn start(&self, t: &str, run: &str, p: Value) -> R<Value> {
        let thread = self.thread(t).await?;
        self.message(json!({"id":run,"threadId":t,"runId":run,"role":"user","text":p["text"].as_str().unwrap_or_default(),"attachments":p["attachments"]})).await?;
        let (generation, account) = self.connect(false).await?;
        validate(&p, &account)?;
        let guide = if let Some(app) = self.app.clone() {
            crate::automation::dispatch(
                app,
                self.dir.clone(),
                "guidance".into(),
                json!({"cwd":thread["cwd"]}),
            )
            .await?
        } else {
            Value::Null
        };
        let mut params = sandbox(&thread);
        if let Some(text) = guide["text"].as_str().filter(|s| !s.is_empty()) {
            params["developerInstructions"] = json!(text);
        }
        let method = if thread["nativeId"].is_string() {
            params["threadId"] = thread["nativeId"].clone();
            params["excludeTurns"] = json!(true);
            "thread/resume"
        } else {
            "thread/start"
        };
        let session = self.client.request(generation, method, params).await?;
        let native = key(&session["thread"], "id")?;
        if thread["nativeId"].is_string() && thread["nativeId"] != native {
            return Err("Codex resumed a different thread.".into());
        }
        let ro = thread["readOnly"] == true;
        tokio::task::spawn_blocking(move || verify_scope(&session, &thread))
            .await
            .msg()??;
        let thread = self.thread(t).await?;
        let (thread_id, native_id) = (t.to_owned(), native.clone());
        self.db(move |s| {
            s.db.execute(
                "UPDATE threads SET native_id=? WHERE id=?",
                params![native_id, thread_id],
            )
            .msg()
        })
        .await?;
        let checkpoint = {
            let mut live = self.live.lock().await;
            let r = live
                .get_mut(t)
                .filter(|r| r.id == run && !r.stopping)
                .ok_or("Cancelled before dispatch.")?;
            r.generation = generation;
            r.native = native.clone();
            r.checkpoint = !ro;
            r.checkpoint_params()
        };
        if !ro {
            let before = self.git("before", checkpoint).await?;
            if before["available"] == false
                || before["warnings"].as_array().is_some_and(|w| w.len() > 1)
            {
                let path = key(&thread, "cwd")?;
                let git = tokio::task::spawn_blocking(move || {
                    Path::new(&path)
                        .ancestors()
                        .any(|a| a.join(".git").exists())
                })
                .await
                .msg()?;
                if git || thread["noGitWarning"] != true {
                    let text = if git {
                        before["warnings"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    } else {
                        "No Git repository here. File restoration is unavailable.".to_owned()
                    };
                    self.message(
                        json!({"id":uid(),"threadId":t,"runId":run,"role":"system","text":text}),
                    )
                    .await?;
                    if !git {
                        self.patch(t, json!({"noGitWarning":true})).await?;
                    }
                }
            }
        }
        let (body, operation) = (p.clone(), run.to_owned());
        let input = self
            .db(move |s| {
                let input = attachments::input(s, &body)?;
                s.db.execute("UPDATE runs SET dispatched=1 WHERE id=?", [operation])
                    .msg()?;
                Ok(input)
            })
            .await?;
        {
            let mut live = self.live.lock().await;
            let r = live
                .get_mut(t)
                .filter(|r| r.id == run && !r.stopping && !r.finishing)
                .ok_or("Cancelled before dispatch.")?;
            r.dispatched = true;
        }
        if p["goalOp"].is_string() {
            return self.begin_goal(generation, t, &native, &p).await;
        }
        let params = json!({"threadId":native,"input":input,"model":p["model"],"effort":p["effort"],"clientUserMessageId":run});
        let ack = self
            .client
            .request(generation, "turn/start", params)
            .await?;
        let id = key(&ack["turn"], "id")?;
        let stopping = {
            let mut live = self.live.lock().await;
            if let Some(r) = live
                .get_mut(t)
                .filter(|r| r.id == run && !r.finishing && !r.terminal)
            {
                if !r.bind(&id) {
                    return Err("Codex turn identity changed. Review this task.".into());
                }
                // The child may now be changing files. A failed checkpoint
                // must not release its lease or stop listening for evidence.
                if let Err(err) = r.save(self).await {
                    self.error(t, err);
                }
                r.stopping
            } else {
                false
            }
        };
        if stopping {
            self.interrupt(generation, &native, &id).await?;
        }
        Ok(json!({"runId":run,"turnId":id}))
    }

    pub(super) async fn finish(
        &self,
        t: &str,
        id: &str,
        status: &str,
        error: Option<String>,
    ) -> R<()> {
        let (checkpoint, turn, partials) = {
            let mut live = self.live.lock().await;
            let Some(r) = live.get_mut(t).filter(|r| r.id == id && !r.finishing) else {
                return Ok(());
            };
            r.finishing = true;
            r.requests.clear();
            (
                r.checkpoint.then(|| r.checkpoint_params()),
                r.turn.clone(),
                std::mem::take(&mut r.items),
            )
        };
        if let Some(p) = checkpoint {
            if let Err(err) = self.git("after", p).await {
                self.error(t, err)
            }
        }
        for mut message in partials.into_values() {
            message["status"] = json!("incomplete");
            message["pending"] = json!(false);
            if let Err(err) = self.message(message.clone()).await {
                self.emit(json!({"kind":"error","threadId":t,"error":err,"unsaved":message}));
            }
        }
        // Retain the reservation until local evidence is durable. Only the
        // SQLite transaction is retried, never Git, a prompt or an approval.
        let mut retry = 0;
        loop {
            let (thread, run, turn, state, error) = (
                t.to_owned(),
                id.to_owned(),
                turn.clone(),
                status.to_owned(),
                error.clone(),
            );
            match self
                .db(move |s| {
                    journal::state(s, &thread, &run, turn.as_deref(), &state, error.as_deref())
                })
                .await
            {
                Ok(()) => break,
                Err(err) => {
                    if retry == 0 {
                        self.error(
                            t,
                            format!("Outcome not saved. Retrying local storage. {err}"),
                        )
                    }
                    retry = (retry + 1).min(5);
                    tokio::time::sleep(std::time::Duration::from_millis(250 << retry)).await;
                }
            }
        }
        self.live.lock().await.remove(t);
        self.count.fetch_sub(1, Ordering::Release);
        self.emit(json!({"kind":"changed","threadId":t,"status":status}));
        if status == "completed" {
            let _ = self.advance.send(t.to_owned());
        }
        Ok(())
    }
    pub(super) async fn steer(&self, p: Value) -> R<Value> {
        let t = key(&p, "threadId")?;
        let turn = key(&p, "turnId")?;
        let (generation, native, id, input) = {
            let live = self.live.lock().await;
            let r = live
                .get(&t)
                .filter(|r| r.turn.as_ref() == Some(&turn) && !r.stopping && !r.finishing)
                .ok_or("The turn changed. Review where to send this draft.")?;
            let body = p.clone();
            let input = self
                .db(move |s| {
                    let input = attachments::input(s, &body)?;
                    journal::record(&s.db, &body, "steer")?;
                    Ok(input)
                })
                .await?;
            (r.generation, r.native.clone(), r.id.clone(), input)
        };
        let token = uid();
        let ack=self.client.request(generation,"turn/steer",json!({"threadId":native,"input":input,"expectedTurnId":turn,"clientUserMessageId":token})).await?;
        if ack["turnId"] != turn {
            return Err("Steering was not confirmed. Check this turn before retrying.".into());
        }
        self.message(json!({"id":token,"threadId":t,"runId":id,"role":"user","text":p["text"].as_str().unwrap_or_default(),"attachments":p["attachments"]})).await?;
        Ok(ack)
    }
    async fn interrupt(&self, g: u64, native: &str, id: &str) -> R<()> {
        self.client
            .request(g, "turn/interrupt", json!({"threadId":native,"turnId":id}))
            .await?;
        Ok(())
    }
    pub(super) async fn stop(&self, p: Value) -> R<Value> {
        let t = key(&p, "threadId")?;
        let mut live = self.live.lock().await;
        let Some(r) = live.get_mut(&t) else {
            self.store("queue", json!({"threadId":t,"op":"pause"}))
                .await?;
            self.changed(&t);
            return Ok(Value::Null);
        };
        if p["runId"].is_string() && p["runId"] != r.id {
            return Err("This task changed. Check the active run.".into());
        }
        if r.finishing || r.terminal {
            self.store("queue", json!({"threadId":t,"op":"pause"}))
                .await?;
            self.changed(&t);
            return Ok(Value::Null);
        }
        if r.stopping {
            return Ok(Value::Null);
        }
        r.stopping = true;
        let (g, native, turn, goal, id) = (
            r.generation,
            r.native.clone(),
            r.turn.clone(),
            r.goal && r.dispatched,
            r.id.clone(),
        );
        let requests = std::mem::take(&mut r.requests);
        if let Err(error) = r.save(self).await {
            self.error(&t, error)
        }
        drop(live);
        for pending in requests.into_values() {
            let _ = self
                .client
                .respond(g, pending.wire, Err("Run stopped.".into()))
                .await;
        }
        if goal {
            let paused = self
                .client
                .request(
                    g,
                    "thread/goal/set",
                    json!({"threadId":native,"status":"paused","origin":"user"}),
                )
                .await;
            match paused {
                Ok(v) => {
                    self.patch(&t, json!({"goal":v["goal"]})).await?;
                    if turn.is_none() {
                        self.finish(&t, &id, "stopped", None).await?
                    }
                }
                Err(err) => {
                    self.error(&t, err);
                }
            }
        }
        if let Some(turn) = turn {
            if let Err(err) = self.interrupt(g, &native, &turn).await {
                let mut live = self.live.lock().await;
                if let Some(r) = live.get_mut(&t).filter(|r| r.id == id && !r.finishing) {
                    r.stopping = false;
                    r.save(self).await?;
                    return Err(err);
                }
            }
        }
        Ok(Value::Null)
    }
}
