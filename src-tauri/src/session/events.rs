use super::*;
use std::time::Duration;

mod choices;
mod elicitation;
mod evidence;
pub(super) use choices::answer_value;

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
    let mut tool_label = None;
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
        "fileChange" | "mcpToolCall" | "dynamicToolCall" => {
            let (title, text) = evidence::details(item);
            tool_label = Some(title);
            ("tool", text)
        }
        "collabAgentToolCall" => {
            tool_label = Some(format!(
                "Codex subagent · {}",
                item["tool"].as_str().unwrap_or("task")
            ));
            let states = item["agentsStates"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, state)| {
                    format!("{id} · {}", state["status"].as_str().unwrap_or("unknown"))
                })
                .collect::<Vec<_>>();
            ("tool", states.join("\n"))
        }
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
    if kind == "fileChange" {
        if let Some(changes) = item["changes"].as_array() {
            m["fileCount"] = changes.len().into();
        }
    }
    if let Some(label) = tool_label {
        m["toolLabel"] = json!(label);
    }
    if item["success"] == false || !item["error"].is_null() {
        m["status"] = json!("failed");
    }
    bound(&mut m);
    Some(m)
}

fn register_agent(agents: &mut HashMap<String, Value>, child: &Value) {
    if let Ok(id) = key(child, "id") {
        let name = child["agentNickname"]
            .as_str()
            .or_else(|| child["agentRole"].as_str())
            .unwrap_or(&id);
        let entry = agents
            .entry(id.clone())
            .or_insert_with(|| json!({"id":id,"name":name,"started":now(),"status":"running"}));
        if name != id {
            entry["name"] = json!(name)
        }
        if child["cwd"].is_string() {
            entry["cwd"] = child["cwd"].clone()
        }
    }
}

impl Engine {
    fn observe_workspace(&self, run: &Run, lease: &crate::lease::Lease, item: &Value, done: bool) {
        if matches!(
            item["type"].as_str(),
            Some("fileChange" | "commandExecution")
        ) {
            lease.observe(item, done);
            self.writer_activity(&run.thread, lease);
        }
    }
    async fn expire_child(&self, r: &mut Run, native: &str) -> R<()> {
        let mut tokens = Vec::new();
        r.requests.retain(|token, req| {
            if req.public["params"]["threadId"] == native {
                tokens.push(token.clone());
                false
            } else {
                true
            }
        });
        if !tokens.is_empty() {
            self.db(move |s| {
                for token in tokens {
                    s.db.execute(
                        "UPDATE decisions SET state='expired' WHERE token=? AND state='pending'",
                        [token],
                    )
                    .msg()?;
                }
                Ok(())
            })
            .await?;
            r.save(self).await?;
        }
        Ok(())
    }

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
        // A second writer can arrive while a permission prompt is open.
        let method = pending.public["method"].as_str().unwrap_or_default();
        if method.ends_with("/requestApproval")
            && !matches!(p["decision"].as_str(), Some("decline" | "cancel"))
        {
            if let Some(reason) = r
                ._lease
                .as_ref()
                .and_then(|lease| lease.approval_conflict(method, &pending.public["params"]))
            {
                return Err(reason);
            }
        }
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
    async fn approval(&self, r: &mut Run, wire: Value, method: &str, mut params: Value) -> R<()> {
        let g = r.generation;
        let native = params["threadId"].as_str().unwrap_or_default();
        let agent = r.agents.get(native);
        let turn = params["turnId"].as_str();
        let matches_turn = if method == elicitation::METHOD && params["turnId"].is_null() {
            r.turn.is_some()
        } else if let Some(agent) = agent {
            turn.is_some() && agent["turnId"].as_str().is_none_or(|id| Some(id) == turn)
        } else {
            turn.is_some() && turn == r.turn.as_deref()
        };
        if r.stopping || r.finishing || !matches_turn || r.turn.is_none() {
            return self
                .client
                .respond(g, wire, Err("Expired request.".into()))
                .await;
        }
        if method == "item/fileChange/requestApproval" {
            if let Some(item) = params["itemId"]
                .as_str()
                .and_then(|id| match agent {
                    Some(agent) => agent["pendingFiles"].get(id),
                    None => r.items.get(&format!("{}:{id}", r.id)),
                })
                .filter(|item| item["itemType"] == "fileChange" && item["truncated"] != true)
            {
                params["proposedChanges"] = item["text"].clone();
            }
        }
        let conflict = r._lease.as_ref().and_then(|lease| {
            method
                .ends_with("/requestApproval")
                .then(|| lease.approval_conflict(method, &params))
                .flatten()
        });
        let Some((options, blocked)) =
            choices::decisions(method, &mut params, r.read_only || conflict.is_some())
        else {
            self.client
                .respond(g, wire, Err("Unsupported request.".into()))
                .await?;
            return self.message(json!({"id":uid(),"threadId":r.thread,"runId":r.id,"role":"system",
                "text":format!("Zero cannot handle this Codex request ({method}). No approval was granted.")})).await;
        };
        if r.requests.values().any(|p| p.wire == wire) {
            return Ok(());
        }
        let blocked = conflict.or(blocked);
        let token = uid();
        let agent = agent.map(|a| json!({"id":a["id"],"name":a["name"],"cwd":a["cwd"]}));
        let public = json!({"requestId":token,"threadId":r.thread,"method":method,"params":params,"decisions":options,"agent":agent,"blockedReason":blocked});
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
                self.bindings
                    .lock()
                    .await
                    .retain(|_, b| !b.belongs_to(generation));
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
        let active = |r: &Run| {
            r.generation == g && r.dispatched && !r.finishing && !r.terminal && !r.native.is_empty()
        };
        if method == "thread/started" {
            let child = &p["thread"];
            if let Some(parent) = child["parentThreadId"].as_str() {
                if let Some(r) = live
                    .values_mut()
                    .find(|r| active(r) && (r.native == parent || r.agents.contains_key(parent)))
                {
                    register_agent(&mut r.agents, child);
                    self.agents_changed(&r.thread);
                }
            }
            return Ok(());
        }
        // A child may issue requests under its own native turn ID. Only follow
        // ancestry observed on this generation of the trusted app-server.
        let direct = live.values().find(|r| active(r) && r.native == native);
        let owner = direct.or_else(|| {
            live.values()
                .find(|r| active(r) && r.agents.contains_key(native))
        });
        let Some(r) = owner
            .map(|r| r.thread.clone())
            .and_then(|id| live.get_mut(&id))
        else {
            drop(live);
            if let Some(wire) = wire {
                self.error("",format!("Rejected {method}. Codex did not identify an active task or a verified subagent."));
                self.client
                    .respond(g, wire, Err("Request outside active run.".into()))
                    .await?
            }
            return Ok(());
        };
        if r.native != native && wire.is_none() && method != "serverRequest/resolved" {
            if matches!(method.as_str(), "item/started" | "item/completed")
                && r.agents
                    .get(native)
                    .is_some_and(|a| a["turnId"].is_null() || a["turnId"] == p["turnId"])
            {
                if let Some(lease) = &r._lease {
                    self.observe_workspace(r, lease, &p["item"], method == "item/completed");
                }
                if let (Some(tools), Some(turn)) = (&mut r.native_tools, p["turnId"].as_str()) {
                    tools.observe(
                        &p["item"],
                        method == "item/completed",
                        Some((native.to_owned(), turn.to_owned())),
                    );
                }
            }
            if matches!(method.as_str(), "item/started" | "item/completed")
                && p["item"]["type"] == "fileChange"
            {
                // Hold only the pending patch for the matching child approval. Never
                // append the child's output to the parent transcript.
                let id = key(&p["item"], "id")?;
                if let Some(agent) = r
                    .agents
                    .get_mut(native)
                    .filter(|a| a["turnId"].is_null() || a["turnId"] == p["turnId"])
                {
                    if method == "item/started" {
                        if let Some(message) = item_message(&r.thread, &r.id, &p["item"], false) {
                            agent["pendingFiles"][&id] = message;
                        }
                    } else if let Some(files) = agent["pendingFiles"].as_object_mut() {
                        files.remove(&id);
                    }
                }
            } else if method == "turn/started" {
                if let Some(agent) = r.agents.get_mut(native) {
                    agent["pendingFiles"] = Value::Null;
                    agent["status"] = json!("running");
                    self.agents_changed(&r.thread);
                    agent["turnId"] = p["turn"]["id"].clone()
                }
            } else if matches!(method.as_str(), "turn/completed" | "thread/closed") {
                if let Some(agent) = r.agents.get_mut(native) {
                    if method == "turn/completed"
                        && agent["turnId"].is_string()
                        && agent["turnId"] != p["turn"]["id"]
                    {
                        return Ok(());
                    }
                    agent["pendingFiles"] = Value::Null;
                    agent["turnId"] = json!("");
                    agent["status"] = json!(outcome(&p["turn"]));
                }
                self.expire_child(r, native).await?;
                if method == "thread/closed" {
                    r.agents.remove(native);
                }
                self.agents_changed(&r.thread);
            }
            return Ok(());
        }
        let (t, run) = (r.thread.clone(), r.id.clone());
        if let Some(wire) = wire {
            if method == "item/tool/call" {
                let invocation = native_tools::admit(r, &p);
                drop(live);
                return self.host_tool(g, wire, p, invocation).await;
            }
            return self.approval(r, wire, &method, p).await;
        }
        if method == "serverRequest/resolved" {
            let mut resolved = None;
            r.requests.retain(|token, req| {
                if req.wire == p["requestId"] && req.public["params"]["threadId"] == native {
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
                    if let Some(tools) = &mut r.native_tools {
                        tools.clear_pending();
                    }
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
                if let Some(lease) = &r._lease {
                    self.observe_workspace(r, lease, &p["item"], done);
                }
                if let Some(tools) = &mut r.native_tools {
                    tools.observe(&p["item"], done, None);
                }
                if p["item"]["type"] == "subAgentActivity" {
                    let item = &p["item"];
                    register_agent(
                        &mut r.agents,
                        &json!({"id":item["agentThreadId"],"agentNickname":item["agentPath"]}),
                    );
                    if let Some(agent) = item["agentThreadId"]
                        .as_str()
                        .and_then(|id| r.agents.get_mut(id))
                    {
                        agent["status"] = json!(match item["kind"].as_str() {
                            Some("completed") => "completed",
                            Some("interrupted") => "stopped",
                            _ => "running",
                        });
                        for field in ["model", "reasoningEffort"] {
                            if item[field].is_string() {
                                agent[field] = item[field].clone();
                            }
                        }
                        self.agents_changed(&r.thread);
                    }
                }
                if p["item"]["type"] == "collabAgentToolCall"
                    && p["item"]["tool"] == "spawnAgent"
                    && p["item"]["senderThreadId"] == r.native
                {
                    for id in p["item"]["receiverThreadIds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        register_agent(&mut r.agents, &json!({"id":id}));
                    }
                    self.agents_changed(&r.thread);
                }
                if let Some(mut m) = item_message(&t, &run, &p["item"], done) {
                    if m["role"] == "tool" {
                        m["toolAt"] = now().into();
                    }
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
