use super::*;
use std::time::Duration;

fn decisions(method: &str, ro: bool) -> Option<Value> {
    match method {
        "item/tool/requestUserInput" => Some(json!(["submit", "cancel"])),
        "item/commandExecution/requestApproval"
        | "item/fileChange/requestApproval"
        | "item/permissions/requestApproval" => Some(if ro {
            json!(["decline"])
        } else {
            json!(["accept", "decline"])
        }),
        _ => None,
    }
}
pub(super) fn answer_value(request: &Value, p: &Value) -> R<Value> {
    let decision = key(p, "decision")?;
    if !request["decisions"]
        .as_array()
        .is_some_and(|v| v.iter().any(|d| d == &decision))
    {
        return Err("Decision unavailable.".into());
    }
    match request["method"].as_str() {
        Some("item/permissions/requestApproval") => {
            let grant = if decision == "accept" {
                request["params"]["permissions"].clone()
            } else {
                json!({})
            };
            Ok(json!({"permissions":grant,"scope":"turn"}))
        }
        Some("item/tool/requestUserInput") => {
            let mut answers = json!({});
            if decision == "submit" {
                for question in request["params"]["questions"]
                    .as_array()
                    .ok_or("Missing questions.")?
                {
                    let id = key(question, "id")?;
                    let a = p["answers"][&id]
                        .as_array()
                        .filter(|a| !a.is_empty() && a.iter().all(Value::is_string))
                        .ok_or("Answer all questions.")?;
                    answers[id] = json!({"answers":a});
                }
            }
            Ok(json!({"answers":answers}))
        }
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => {
            Ok(json!({"decision":decision}))
        }
        _ => Err("Unsupported request.".into()),
    }
}

pub(super) fn outcome(turn: &Value) -> &'static str {
    match turn["status"].as_str() {
        Some("completed") => "completed",
        Some("interrupted") => "stopped",
        Some("failed") => "failed",
        _ => "needsReview",
    }
}

fn bound(m: &mut Value) {
    let max = if m["role"] == "tool" {
        65536
    } else {
        2 * 1024 * 1024
    };
    if let Some(text) = m["text"].as_str().filter(|s| s.len() > max) {
        let mut offset = text.len() - max;
        while !text.is_char_boundary(offset) {
            offset += 1
        }
        m["text"] = json!(format!("Earlier output truncated\n{}", &text[offset..]));
        m["truncated"] = json!(true);
    }
}
pub(super) fn item_message(t: &str, run: &str, item: &Value, done: bool) -> Option<Value> {
    let id = item["id"].as_str()?;
    let kind = item["type"].as_str()?;
    let (role, text) = match kind {
        "userMessage" | "reasoning" => return None,
        "agentMessage" => (
            "assistant",
            item["text"].as_str().unwrap_or_default().to_owned(),
        ),
        "plan" => ("plan", item["text"].as_str().unwrap_or_default().to_owned()),
        "commandExecution" => (
            "tool",
            item["aggregatedOutput"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        ),
        "fileChange" => (
            "tool",
            item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["path"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "collabAgentToolCall" => (
            "tool",
            format!(
                "Codex subagent · {}\n{}",
                item["tool"].as_str().unwrap_or("task"),
                item["agentsStates"]
            ),
        ),
        "mcpToolCall" | "dynamicToolCall" => (
            "tool",
            format!(
                "{} · {}",
                item["server"].as_str().unwrap_or("Tool"),
                item["tool"].as_str().unwrap_or_default()
            ),
        ),
        "webSearch" => (
            "tool",
            format!("Search · {}", item["query"].as_str().unwrap_or_default()),
        ),
        "contextCompaction" => ("system", "Compacting conversation context".into()),
        _ => return None,
    };
    let status = item["status"]
        .as_str()
        .unwrap_or(if done { "completed" } else { "running" });
    let mut m = json!({"id":format!("{run}:{id}"),"threadId":t,"runId":run,"role":role,"text":text,"status":status,
        "command":item["command"],"cwd":item["cwd"],"exitCode":item["exitCode"],"itemType":kind});
    bound(&mut m);
    Some(m)
}

impl Engine {
    // An idle notification can precede the terminal event. Give the event
    // pump time to drain, then read only the exact turn we dispatched.
    async fn verify_idle(
        &self,
        t: String,
        run: String,
        g: u64,
        native: String,
        turn: String,
    ) -> R<()> {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let matches = |r: &Run| {
            r.id == run
                && r.generation == g
                && r.turn.as_ref() == Some(&turn)
                && !r.finishing
                && !r.terminal
        };
        if !self.live.lock().await.get(&t).is_some_and(matches) {
            return Ok(());
        }
        let result = self
            .client
            .request(
                g,
                "thread/turns/list",
                json!({
                    "threadId":native,"limit":1,"sortDirection":"desc","itemsView":"full"
                }),
            )
            .await;
        let mut live = self.live.lock().await;
        let Some(r) = live.get_mut(&t).filter(|r| matches(r)) else {
            return Ok(());
        };
        let turn_data = result
            .ok()
            .and_then(|v| (v["data"][0]["id"] == turn).then(|| v["data"][0].clone()))
            .unwrap_or_default();
        if turn_data["status"] == "inProgress" {
            return Ok(());
        }
        let status = outcome(&turn_data);
        let error = if status == "needsReview" {
            Some(
                "Codex went idle without a confirmed outcome. Inspect changes before continuing."
                    .into(),
            )
        } else {
            turn_data["error"]["message"].as_str().map(str::to_owned)
        };
        for item in turn_data["items"].as_array().into_iter().flatten() {
            if let Some(message) = item_message(&t, &run, item, true) {
                r.items.remove(&key(&message, "id")?);
                self.message(message).await?;
            }
        }
        r.terminal = true;
        r.requests.clear();
        drop(live);
        self.finish(&t, &run, status, error).await
    }

    pub(super) async fn answer(&self, p: Value) -> R<Value> {
        let t = key(&p, "threadId")?;
        let token = key(&p, "requestId")?;
        let mut live = self.live.lock().await;
        let r = live
            .get_mut(&t)
            .filter(|r| !r.stopping && !r.finishing)
            .ok_or("The run ended.")?;
        let pending = r
            .requests
            .get(&token)
            .ok_or("This request expired or has already been answered.")?;
        let result = answer_value(&pending.public, &p)?;
        let g = r.generation;
        let (key, run, decision) = (token.clone(), r.id.clone(), key(&p, "decision")?);
        self.db(move |s| {
            if s.db
                .execute(
                    "UPDATE decisions SET state=?,at=? WHERE token=? AND run=? AND state='pending'",
                    params![decision, now(), key, run],
                )
                .msg()?
                != 1
            {
                return Err("Request expired.".into());
            }
            Ok(())
        })
        .await?;
        let req = r.requests.remove(&token).ok_or("Request expired.")?;
        let sent = self.client.respond(g, req.wire, Ok(result)).await;
        r.save(self).await?;
        sent?;
        Ok(Value::Null)
    }
    async fn approval(&self, r: &mut Run, wire: Value, method: &str, params: Value) -> R<()> {
        let g = r.generation;
        let Some(options) = decisions(method, r.read_only).filter(|_| {
            !r.stopping
                && !r.finishing
                && r.turn.is_some()
                && params["turnId"].as_str() == r.turn.as_deref()
        }) else {
            return self
                .client
                .respond(g, wire, Err("Unsupported or expired request.".into()))
                .await;
        };
        if r.requests.values().any(|p| p.wire == wire) {
            return Ok(());
        }
        let token = uid();
        let public = json!({"requestId":token,"threadId":r.thread,"method":method,"params":params,"decisions":options});
        let (key, run, m) = (token.clone(), r.id.clone(), method.to_owned());
        if let Err(err) = self
            .db(move |s| {
                s.db.execute(
                    "INSERT INTO decisions VALUES(?,?,?,'pending',?)",
                    params![key, run, m, now()],
                )
                .msg()
            })
            .await
        {
            let _ = self
                .client
                .respond(g, wire, Err("Could not save this request.".into()))
                .await;
            return Err(err);
        }
        r.requests.insert(
            token,
            Pending {
                wire,
                public: public.clone(),
            },
        );
        r.save(self).await?;
        self.emit(json!({"kind":"request","threadId":r.thread,"request":public}));
        Ok(())
    }
    pub(super) async fn event(&'static self, event: Event) -> R<()> {
        let (g, method, wire, p) = match event {
            Event::Message {
                generation,
                method,
                id,
                params,
            } => (generation, method, id, params),
            Event::Closed { generation, reason } => {
                if self
                    .generation
                    .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    *self.identity.lock().await = json!({"connected":false,"models":[]});
                    self.emit(json!({"kind":"account","error":reason}));
                }
                let live = self.live.lock().await;
                for r in live
                    .values()
                    .filter(|r| r.generation == generation && r.dispatched && !r.terminal)
                {
                    let (t, id, error) = (r.thread.clone(), r.id.clone(), reason.clone());
                    tauri::async_runtime::spawn(async move {
                        if let Err(err) = self.finish(&t, &id, "needsReview", Some(error)).await {
                            self.error(&t, err)
                        }
                    });
                }
                return Ok(());
            }
        };
        if g != self.generation.load(Ordering::Acquire) {
            return Ok(());
        }
        if method == "account/login/completed" || method == "account/updated" {
            tauri::async_runtime::spawn(async move {
                if let Err(e) = self.connect(true).await {
                    self.error("", e)
                }
            });
            return Ok(());
        }
        if method == "account/rateLimits/updated" {
            self.identity.lock().await["rateLimits"] = p["rateLimits"].clone();
            self.emit(json!({"kind":"account"}));
            return Ok(());
        }
        let native = p["threadId"].as_str().unwrap_or_default();
        let mut live = self.live.lock().await;
        let Some(r) = live
            .values_mut()
            .find(|r| r.generation == g && r.native == native && !r.finishing && !r.terminal)
        else {
            if let Some(wire) = wire {
                self.client
                    .respond(g, wire, Err("Request outside active run.".into()))
                    .await?
            }
            return Ok(());
        };
        let (t, run) = (r.thread.clone(), r.id.clone());
        if let Some(wire) = wire {
            return self.approval(r, wire, &method, p).await;
        }
        if method == "serverRequest/resolved" {
            let mut resolved = None;
            r.requests.retain(|token, req| {
                if req.wire == p["requestId"] {
                    resolved = Some(token.clone());
                    false
                } else {
                    true
                }
            });
            if let Some(token) = resolved {
                self.db(move |s| {
                    s.db.execute(
                        "UPDATE decisions SET state='expired' WHERE token=?",
                        [token],
                    )
                    .msg()
                })
                .await?;
                r.save(self).await?;
            }
            return Ok(());
        }
        if method == "thread/tokenUsage/updated" {
            return self.patch(&t, json!({"usage":p["tokenUsage"]})).await;
        }
        if method == "thread/status/changed"
            && !r.goal
            && matches!(
                p["status"]["type"].as_str(),
                Some("idle" | "systemError" | "notLoaded")
            )
        {
            if let Some(turn) = r.turn.clone() {
                let native = native.to_owned();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = self.verify_idle(t.clone(), run, g, native, turn).await {
                        self.error(&t, err)
                    }
                });
            }
            return Ok(());
        }
        if method == "thread/goal/updated" || method == "thread/goal/cleared" {
            self.patch(&t, json!({"goal":p["goal"]})).await?;
            if r.goal && p["goal"]["status"] != "active" {
                r.goal = false;
                if r.turn.is_none() {
                    drop(live);
                    return self
                        .finish(
                            &t,
                            &run,
                            if p["goal"]["status"] == "complete" {
                                "completed"
                            } else {
                                "stopped"
                            },
                            None,
                        )
                        .await;
                }
            }
            return Ok(());
        }
        let turn = p["turn"]["id"].as_str().or_else(|| p["turnId"].as_str());
        if method == "turn/started" {
            if turn.is_some_and(|id| r.bind(id)) {
                r.save(self).await?;
            }
            return Ok(());
        }
        if turn.is_none() || r.turn.as_deref() != turn {
            return Ok(());
        }
        match method.as_str() {
            "turn/completed" => {
                let status = outcome(&p["turn"]);
                let error = p["turn"]["error"]["message"].as_str().map(str::to_owned);
                if r.goal && status == "completed" && !r.stopping {
                    r.turn = None;
                    r.items.clear();
                    return Ok(());
                }
                r.terminal = true;
                r.requests.clear();
                drop(live);
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = self.finish(&t, &run, status, error).await {
                        self.error(&t, err)
                    }
                });
            }
            "turn/plan/updated" => {
                let text = p["plan"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        format!(
                            "{}  {}",
                            if s["status"] == "completed" {
                                "✓"
                            } else {
                                "–"
                            },
                            s["step"].as_str().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.message(json!({"id":format!("{run}:plan"),"threadId":t,"runId":run,"role":"plan","text":text})).await?;
            }
            "item/started" | "item/completed" => {
                let done = method == "item/completed";
                if let Some(mut m) = item_message(&t, &run, &p["item"], done) {
                    let id = key(&m, "id")?;
                    if done {
                        if let Some(old) = r.items.remove(&id) {
                            if m["text"] == "" {
                                m["text"] = old["text"].clone();
                                m["truncated"] = old["truncated"].clone()
                            }
                        }
                    } else {
                        if r.items.contains_key(&id) {
                            return Ok(());
                        }
                        r.items.insert(id, m.clone());
                    }
                    self.message(m).await?;
                }
            }
            "item/agentMessage/delta" | "item/commandExecution/outputDelta" | "item/plan/delta" => {
                let id = format!("{run}:{}", key(&p, "itemId")?);
                let Some(m) = r.items.get_mut(&id) else {
                    return Ok(());
                };
                let delta = p["delta"].as_str().unwrap_or_default();
                if let Value::String(text) = &mut m["text"] {
                    text.push_str(delta)
                }
                bound(m);
                if m["pending"] != true {
                    m["pending"] = json!(true);
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let mut live = self.live.lock().await;
                        if let Some(m) = live.get_mut(&t).and_then(|r| r.items.get_mut(&id)) {
                            m["pending"] = json!(false);
                            if let Err(err) = self.message(m.clone()).await {
                                self.error(&t, err)
                            }
                        }
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }
}
