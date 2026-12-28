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
    if p["model"].as_str().unwrap_or_default().is_empty() {
        p["model"] = thread["model"].clone();
    }
    // A queued model can differ from the active one and have no effort options.
    if p["model"] == thread["model"] && p["effort"].as_str().unwrap_or_default().is_empty() {
        p["effort"] = thread["effort"].clone();
    }
    if p["attachments"].is_null() {
        p["attachments"] = json!([])
    }
}

pub(super) fn validate<'a>(p: &Value, identity: &'a Value) -> R<&'a Value> {
    if identity["account"].is_null() {
        return Err("Sign in to Codex before sending.".into());
    }
    let model = if let Some(models) = identity["models"].as_array().filter(|m| !m.is_empty()) {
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
        model
    } else {
        &Value::Null
    };
    speed::check(model, &p["serviceTier"])?;
    Ok(model)
}
pub(super) fn sandbox(thread: &Value) -> Value {
    permissions::sandbox(thread)
}

pub(super) fn verify_scope(session: &Value, thread: &Value) -> R<()> {
    if !permissions::matches(session, thread) {
        return Err(format!("Codex returned {} with {} approvals and {} review. No message sent. Check the permission mode and Codex settings.",
            session["sandbox"]["type"].as_str().unwrap_or("unknown access"),
            session["approvalPolicy"].as_str().unwrap_or("custom"),
            session["approvalsReviewer"].as_str().unwrap_or("unknown")));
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
    pub(super) async fn send(&'static self, p: Value, queued: bool) -> R<Value> {
        self.admit(p, queued, None).await
    }

    pub(super) async fn admit(
        &'static self,
        p: Value,
        queued: bool,
        reservation: Option<compare::Slot>,
    ) -> R<Value> {
        self.admit_inner(p, queued, reservation, None, None).await
    }

    pub(super) async fn resume_turn(&'static self, thread: String, prior: String) -> R<Value> {
        self.admit_inner(json!({"threadId":thread}), false, None, None, Some(prior))
            .await
    }

    pub(super) async fn dispatch_job(&'static self, job: String, target: String) -> R<Value> {
        self.admit_inner(json!({"threadId":target}), false, None, Some(job), None)
            .await
    }

    async fn admit_inner(
        &'static self,
        mut p: Value,
        queued: bool,
        reservation: Option<compare::Slot>,
        job: Option<String>,
        resume: Option<String>,
    ) -> R<Value> {
        let t = key(&p, "threadId")?;
        let mut live = self.live.lock().await;
        if super::branch::rewinding(&t) {
            return Err("Wait for this task to finish rewinding.".into());
        }
        if let Some(id) = job.clone() {
            p = self.db(move |s| orchestration::prepare(s, &id)).await?;
            if p.is_null() {
                return Ok(Value::Null);
            }
        }
        // Convert our reservation to an active run under the same lock.
        drop(reservation);
        let thread = self.thread(&t).await?;
        if thread["archived"] == true {
            return Err("Restore this task before sending a message.".into());
        }
        if let Some(prior) = resume {
            // Check the expected run under the same lock as admission. A double
            // click or a different sender cannot continue a newer conversation.
            let current = thread.clone();
            p = self
                .db(move |s| journal::continuation(&s.db, &current, &prior))
                .await?;
        }
        if queued {
            if live.contains_key(&t) {
                return Ok(Value::Null);
            }
            let id = t.clone();
            p = self.db(move |s| journal::list(&s.db, Some(&id))).await?[0].clone();
            if p.is_null() || p["paused"] == true {
                return Ok(Value::Null);
            }
            // Jobs queued before speed selection existed always run at Standard.
            if p["serviceTier"].is_null() {
                p["serviceTier"] = json!("default");
            }
        } else if !p["revision"].is_null() && p["revision"] != thread["revision"] {
            return Err("Draft changed. Review it before sending.".into());
        }
        if !p["studioWorkflow"].is_null() {
            if queued
                || p["mode"] != "send"
                || thread["checkpointPending"] == true
                || thread["runId"] != p["previousRun"]
                || (p["studioWorkflow"]["review"] == true && thread["readOnly"] != true)
            {
                return Err("Specialist task changed. Review it before dispatch.".into());
            }
            crate::studio::workflow::verify(&t, &p["studioWorkflow"])?;
        }
        if thread["permissionLocked"] == true && thread["readOnly"] != true {
            return Err("The parent is read-only. Select Read only before continuing.".into());
        }
        if thread["plan"] == true && p["goalOp"].is_string() {
            return Err("Switch to Build before starting a goal.".into());
        }
        if !queued {
            if (p["permission"].is_string() && p["permission"] != thread["permission"])
                || (p["plan"].is_boolean() && (p["plan"] == true) != (thread["plan"] == true))
            {
                return Err("Task settings changed. Check the current mode before sending.".into());
            }
            let paths = p["paths"].clone();
            let tier = speed::selection(&p, &thread).msg()?;
            p = json!({"serviceTier":tier,"teamJob":job,"paths":paths,"threadId":t,"text":p["text"],"attachments":p["attachments"],"model":p["model"],"effort":p["effort"],
                "studioWorkflow":p["studioWorkflow"],
                "permission":permissions::mode(&thread),"plan":thread["plan"]==true,
                "mode":p["mode"],"goalOp":p["goalOp"],"tokenBudget":p["tokenBudget"],"operationId":p["operationId"],"cwd":thread["cwd"],"readOnly":thread["readOnly"]});
        }
        options(&thread, &mut p);
        if p["serviceTier"] != "default" {
            // Reject stale tiers before consuming a pending message. Recheck
            // after connecting in case the account changed during startup.
            let identity = self.identity.lock().await;
            if identity["connected"] == true {
                validate(&p, &identity)?;
            }
        }
        // A user can submit another prompt while the last result is visible
        // but its checkout is still locked. Use the existing durable queue.
        let saving = thread["checkpointPending"] == true && thread["status"] == "completed";
        if !queued
            && (p["mode"] == "queue" || (saving && p["mode"] == "send" && p["goalOp"].is_null()))
        {
            let paused = live
                .get(&t)
                .is_none_or(|r| r.stopping || (r.finishing && !saving));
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
        if queued
            && (p["cwd"] != thread["cwd"]
                || p["readOnly"] != thread["readOnly"]
                || permissions::mode(&p) != permissions::mode(&thread)
                || (p["plan"] == true) != (thread["plan"] == true))
        {
            return Err(
                "Workspace, mode or permissions changed. Recreate this queued instruction.".into(),
            );
        }
        let run = uid();
        let read_only = thread["readOnly"] == true;
        let cwd = key(&thread, "cwd")?;
        let (body, r, c, n) = (
            p.clone(),
            run.clone(),
            cwd.clone(),
            live.len() + self.reserved.load(Ordering::Acquire),
        );
        let (lease, message) = self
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
                    Some(crate::lease::interactive(path)?)
                };
                if body["teamJob"].is_string() {
                    if let Some(l) = &lease {
                        l.reserve_outputs(&body["paths"])?;
                    }
                }
                attachments::input(s, &body)?;
                let message = journal::reserve(s, &body, &r, queued)?;
                Ok((lease, message))
            })
            .await?;
        let native = thread["nativeId"].as_str().unwrap_or_default().to_owned();
        let goal = p["goalOp"].is_string();
        live.insert(
            t.clone(),
            Run {
                native_tools: None,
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
                checkpoint: Checkpoint::None,
                terminal: false,
                finishing: false,
                requests: HashMap::new(),
                agents: HashMap::new(),
                items: HashMap::new(),
                goal,
            },
        );
        self.count.fetch_add(1, Ordering::Release);
        drop(live);
        // The journal already committed the user row. Publish it before setup
        // without rewriting the row and its search index.
        self.emit(json!({"kind":"message","threadId":t,"message":message}));
        self.changed(&t);
        // The actual dispatch outlives cancellation of the Tauri command.
        tauri::async_runtime::spawn(async move {
            let result = self.start(&t, &run, thread, p).await;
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

    async fn start(&'static self, t: &str, run: &str, thread: Value, p: Value) -> R<Value> {
        let guidance = async {
            let Some(app) = self.app.clone() else {
                return Ok(Value::Null);
            };
            crate::automation::dispatch(
                app,
                self.dir.clone(),
                "guidance".into(),
                json!({"cwd":thread["cwd"]}),
            )
            .await
        };
        let ((generation, account), guide) = tokio::try_join!(self.connect(false), guidance)?;
        let catalog_model = validate(&p, &account)?;
        permissions::check(&thread, &account)?;
        let mut params = sandbox(&thread);
        // Native goals start through thread/goal/set without a turn/start.
        if p["goalOp"].is_string() {
            params["serviceTier"] = if p["serviceTier"] == "default" {
                Value::Null
            } else {
                p["serviceTier"].clone()
            };
        }
        // The reservation wrote the requested model after we read this row.
        if p["model"].is_string() {
            params["model"] = p["model"].clone();
        }
        if let Some(text) = guide["text"].as_str().filter(|s| !s.is_empty()) {
            params["developerInstructions"] = json!(text);
        }
        let (session, binding) = self.open_session(generation, t, &thread, params).await?;
        let native = key(&session["thread"], "id")?;
        if thread["nativeId"].is_string() && thread["nativeId"] != native {
            return Err("Codex resumed a different thread.".into());
        }
        let ro = thread["readOnly"] == true;
        if !ro
            && session["sandbox"]["type"] == "readOnly"
            && !permissions::matches(&session, &thread)
        {
            let id = t.to_owned();
            self.db(move |s| {
                s.db.execute("UPDATE threads SET read_only=1,extra=json_set(extra,'$.permission','readOnly') WHERE id=?", [id]).msg()?;
                Ok(())
            }).await?;
            return Err("Codex restricted this task to read-only. No message sent. Check the Windows sandbox and Codex policy before retrying.".into());
        }
        let model = if p["model"].is_string() {
            &p["model"]
        } else {
            &session["model"]
        };
        let collaboration =
            permissions::collaboration(thread["plan"] == true, &account, model, &p["effort"])?;
        // The live reservation prevents changing the workspace or policy.
        // Reuse the verified settings and avoid rewriting an existing binding.
        let (thread, session) = tokio::task::spawn_blocking(move || {
            verify_scope(&session, &thread)?;
            Ok::<_, String>((thread, session))
        })
        .await
        .msg()??;
        let tools_version = if binding.studio {
            native_tools::STUDIO_TOOLS_VERSION as i64
        } else {
            native_tools::THREAD_TOOLS_VERSION as i64
        };
        let tools = self.bind_tools(t, binding, &session, &thread).await;
        let checkpoint = {
            let mut live = self.live.lock().await;
            let r = live
                .get_mut(t)
                .filter(|r| r.id == run && !r.stopping)
                .ok_or("Cancelled before dispatch.")?;
            r.generation = generation;
            r.native = native.clone();
            r.native_tools = tools;
            r.checkpoint_params()
        };
        // The two databases are independent. Always finish both tasks: even
        // if binding fails, finish() must know about any acquired checkpoint.
        let bind = async {
            if thread["nativeId"].is_string() {
                return Ok(());
            }
            let (thread_id, native_id) = (t.to_owned(), native.clone());
            self.db(move |s| {
                s.db.execute(
                    "UPDATE threads SET native_id=?,extra=json_set(extra,'$.dynamicToolsVersion',?) WHERE id=?",
                    params![native_id, tools_version, thread_id],
                )
                .msg()?;
                Ok(())
            })
            .await
        };
        let baseline = async {
            if ro {
                return Ok(None);
            }
            let before = self.git("before", checkpoint).await?;
            let mut live = self.live.lock().await;
            let r = live
                .get_mut(t)
                .filter(|r| r.id == run)
                .ok_or("Task changed.")?;
            r.checkpoint = if before["available"] == true {
                Checkpoint::Captured
            } else {
                Checkpoint::Unavailable
            };
            Ok::<_, String>(Some(before))
        };
        let (binding, baseline) = tokio::join!(bind, baseline);
        binding?;
        if let Some(before) = baseline? {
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
        if !p["studioWorkflow"].is_null() {
            crate::studio::workflow::verify(t, &p["studioWorkflow"])?;
        }
        let (body, operation) = (p.clone(), run.to_owned());
        let mut input = self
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
            if let (Some(note), Some(parts)) = (
                r._lease.as_ref().and_then(crate::lease::Lease::context),
                input.as_array_mut(),
            ) {
                parts.push(json!({"type":"text","text":note}));
            }
            r.dispatched = true;
        }
        if p["goalOp"].is_string() {
            return self.begin_goal(generation, t, &native, &p).await;
        }
        let mut params = json!({"threadId":native,"input":input,"model":p["model"],"effort":p["effort"],"clientUserMessageId":run});
        speed::apply(
            &mut params,
            &p["serviceTier"],
            catalog_model["legacySpeed"] == true,
        );
        if let Some(mode) = collaboration {
            params["collaborationMode"] = mode;
        }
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
        let (mut checkpoint, saving, turn, partials, tools) = {
            let mut live = self.live.lock().await;
            let Some(r) = live.get_mut(t).filter(|r| r.id == id && !r.finishing) else {
                return Ok(());
            };
            r.finishing = true;
            r.requests.clear();
            (
                (!matches!(r.checkpoint, Checkpoint::None)).then(|| r.checkpoint_params()),
                status == "completed" && matches!(r.checkpoint, Checkpoint::Captured),
                r.turn.clone(),
                std::mem::take(&mut r.items),
                r.native_tools.take(),
            )
        };
        // A terminal notification may race an in-flight host edit. Wait for
        // any commit in progress before the after-image or lease release.
        if let Some(tools) = tools {
            tools.finish(id).await;
        }
        // Collect attribution after a racing native edit has finished.
        if let Some(params) = &mut checkpoint {
            let live = self.live.lock().await;
            if let Some(lease) = live.get(t).and_then(|r| r._lease.as_ref()) {
                lease.checkpoint(params);
            }
        }
        if let Some(p) = checkpoint.take_if(|_| !saving) {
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
                    journal::save_state(
                        s,
                        &thread,
                        &run,
                        turn.as_deref(),
                        &state,
                        error.as_deref(),
                        saving,
                    )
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
        let mut advance = status == "completed";
        if advance && turn.is_some() {
            self.suggestions.ready(t, id);
        }
        if let Some(p) = checkpoint {
            // The response is durable. Publish it now, while the finish task
            // retains its writer lease and blocks promotion until Git finishes.
            self.emit(json!({"kind":"changed","threadId":t,"status":status}));
            let failure = match self.git("after", p).await {
                Ok(v) if v["available"] == true => None,
                Ok(v) => Some(
                    v["warnings"]
                        .as_array()
                        .and_then(|w| w.last())
                        .and_then(Value::as_str)
                        .unwrap_or("Checkpoint unavailable.")
                        .to_owned(),
                ),
                Err(e) => Some(e),
            };
            if let Some(err) = &failure {
                advance = false;
                self.error(t, format!("Could not save the checkpoint. {err}"));
            }
            let mut retry = 0;
            loop {
                let (thread, run, err) = (t.to_owned(), id.to_owned(), failure.clone());
                let mut live = self.live.lock().await;
                match self
                    .db(move |s| journal::settle_checkpoint(s, &thread, &run, err.as_deref()))
                    .await
                {
                    Ok(()) => {
                        live.remove(t);
                        break;
                    }
                    Err(err) => {
                        drop(live);
                        if retry == 0 {
                            self.error(t, format!("Retrying checkpoint status save. {err}"));
                        }
                        retry = (retry + 1).min(5);
                        tokio::time::sleep(std::time::Duration::from_millis(250 << retry)).await;
                    }
                }
            }
            self.changed(t);
        } else {
            self.live.lock().await.remove(t);
            self.emit(json!({"kind":"changed","threadId":t,"status":status}));
        }
        self.count.fetch_sub(1, Ordering::Release);
        if advance {
            let _ = self.advance.send(t.to_owned());
        }
        Ok(())
    }
    pub(super) async fn steer(&self, p: Value) -> R<Value> {
        self.steer_from(p, None).await
    }
    pub(super) async fn steer_from(&self, p: Value, source: Option<(&str, &str)>) -> R<Value> {
        let t = key(&p, "threadId")?;
        let turn = key(&p, "turnId")?;
        let token = uid();
        let (generation, native, id, input, p) = {
            let live = self.live.lock().await;
            let r = live
                .get(&t)
                .filter(|r| r.turn.as_ref() == Some(&turn) && !r.stopping && !r.finishing)
                .ok_or("The turn changed. Review where to send this draft.")?;
            if let Some((owner, run)) = source {
                orchestration::verify_caller(&live, owner, run)?;
                let (a, b) = (owner.to_string(), t.clone());
                self.db(move |s| orchestration::check_steer(s, &a, &b))
                    .await?;
            }
            let (run, message_id) = (r.id.clone(), token.clone());
            let queued = p["queueId"].is_string();
            let (input, body) = self
                .db(move |s| {
                    if let Some(id) = p["queueId"].as_str() {
                        return journal::take_for_steer(
                            s,
                            &key(&p, "threadId")?,
                            id,
                            &message_id,
                            &run,
                        );
                    }
                    let input = attachments::input(s, &p)?;
                    journal::record(&s.db, &p, "steer")?;
                    Ok((input, p))
                })
                .await?;
            if queued {
                // Also publish the provisional row to an already-open timeline.
                self.emit(json!({"kind":"message","threadId":t,"message":{
                    "id":token,"threadId":t,"runId":r.id,"seq":body["localSeq"],
                    "role":"user","text":body["text"],"attachments":body["attachments"],"status":"unconfirmed"
                }}));
                self.changed(&t);
            }
            (r.generation, r.native.clone(), r.id.clone(), input, body)
        };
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
        if let Some(tools) = &r.native_tools {
            tools.cancel(&r.id);
        }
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
