use super::*;
use crate::session::events::{item_message, outcome};

impl Engine {
    pub(super) async fn connect(&self, refresh: bool) -> R<(u64, Value)> {
        let _lock = self.connection.lock().await;
        let g = self.client.connect().await?;
        if !refresh && self.generation.load(Ordering::Acquire) == g {
            let identity = self.identity.lock().await;
            if identity["connected"] == true {
                return Ok((g, identity.clone()));
            }
        }
        self.generation.store(g, Ordering::Release);
        let info = self
            .client
            .request(g, "account/read", json!({"refreshToken":false}))
            .await?;
        let account = match info["account"]["type"].as_str() {
            Some("apiKey") => json!("API key"),
            Some(other) => json!(info["account"]["email"].as_str().unwrap_or(other)),
            None if info["requiresOpenaiAuth"] == false => json!("Codex"),
            None => Value::Null,
        };
        let mut models = vec![];
        let mut limits = Value::Null;
        if !account.is_null() {
            let mut cursor = Value::Null;
            loop {
                let result = self
                    .client
                    .request(g, "model/list", json!({"cursor":cursor,"limit":100}))
                    .await?;
                models.extend_from_slice(
                    result["data"]
                        .as_array()
                        .ok_or("Incompatible Codex model list. Update Codex.")?,
                );
                cursor = result["nextCursor"].clone();
                if !cursor.is_string() || models.len() >= 500 {
                    break;
                }
            }
            if let Ok(v) = self
                .client
                .request(g, "account/rateLimits/read", json!({}))
                .await
            {
                limits = v["rateLimits"].clone()
            }
        }
        if self.generation.load(Ordering::Acquire) != g {
            return Err("Codex disconnected during setup.".into());
        }
        let identity = json!({"account":account,"version":self.client.version(),"connected":true,"models":models,"rateLimits":limits});
        *self.identity.lock().await = identity.clone();
        self.emit(json!({"kind":"account"}));
        Ok((g, identity))
    }

    async fn reconcile(&self, thread: Value, manual: bool) -> R<Value> {
        let t = key(&thread, "id")?;
        if thread["status"] != "needsReview" {
            return Err("This task does not require review.".into());
        }
        let run = key(&thread, "runId")?;
        let (status, error) = if manual {
            (
                "partial",
                Some("Outcome unresolved. Workspace reviewed manually.".to_string()),
            )
        } else {
            let turn = key(&thread, "turnId")
                .map_err(|_| "No confirmed turn ID. Review local changes before acknowledging.")?;
            let native = key(&thread, "nativeId")?;
            let g = self.client.connect().await?;
            let page = self
                .client
                .request(
                    g,
                    "thread/turns/list",
                    json!({"threadId":native,"limit":10,"sortDirection":"desc","itemsView":"full"}),
                )
                .await?;
            let native_turn=page["data"].as_array().into_iter().flatten().find(|item|item["id"]==turn)
                .ok_or("Turn not found. No action was repeated. Inspect Codex history and local changes.")?;
            let result = outcome(native_turn);
            if result == "needsReview" {
                return Err("Codex has no final outcome for this turn.".into());
            }
            for item in native_turn["items"].as_array().into_iter().flatten() {
                if let Some(m) = item_message(&t, &run, item, true) {
                    self.message(m).await?;
                }
            }
            (
                result,
                native_turn["error"]["message"].as_str().map(str::to_owned),
            )
        };
        let id = t.clone();
        self.db(move |s| journal::state(s, &id, &run, None, status, error.as_deref()))
            .await?;
        self.changed(&t);
        self.thread(&t).await
    }

    async fn compare(&'static self, thread: &Value, p: &Value) -> R<Value> {
        let text = key(p, "text")?;
        if thread["readOnly"] == true {
            return Err("Start a comparison in a writable project.".into());
        }
        let mut base = p["base"].clone();
        let mut children = vec![];
        for (label, key) in [("A", "modelA"), ("B", "modelB")] {
            let branch = format!("zero/compare-{}-{}", &uid()[..12], label);
            let mut request = json!({"cwd":thread["cwd"],"branch":branch,"base":base});
            let preview = self.git("worktreePreview", request.clone()).await?;
            base = preview["base"].clone();
            request["token"] = preview["token"].clone();
            let checkout = self.git("worktree", request).await?;
            if checkout["base"] != base {
                return Err("Worktree base changed. Inspect the created worktrees.".into());
            }
            let child=self.store("createLinked",json!({"parentId":thread["id"],"projectId":thread["projectId"],"cwd":checkout["path"],
                "title":format!("Approach {label}"),"model":p[key],"readOnly":false})).await?;
            children.push(child);
            self.changed("");
        }
        let send = |child: &Value| self.send(json!({"threadId":child["id"],"text":text}), false);
        let (a, b) = tokio::join!(send(&children[0]), send(&children[1]));
        a?;
        b?;
        Ok(Value::Array(children))
    }

    pub(super) async fn begin_goal(&self, g: u64, t: &str, native: &str, p: &Value) -> R<Value> {
        let mut params = json!({"threadId":native,"status":"active","origin":"user"});
        if p["goalOp"] == "set" {
            params["objective"] = p["text"].clone();
            params["tokenBudget"] = p["tokenBudget"].clone();
        }
        self.patch(t, json!({"goalIntent":params})).await?;
        let result = self.client.request(g, "thread/goal/set", params).await?;
        let goal = result["goal"].clone();
        self.patch(t, json!({"goal":goal,"goalIntent":null}))
            .await?;
        if goal["status"] != "active" {
            return Err("Codex did not activate this goal. Review its status.".into());
        }
        Ok(goal)
    }

    pub(super) async fn control(&'static self, action: &str, p: Value) -> R<Value> {
        if action == "login" || action == "cancelLogin" {
            let (g, _) = self.connect(false).await?;
            return if action == "login" {
                self.client
                    .request(g, "account/login/start", json!({"type":"chatgpt"}))
                    .await
            } else {
                self.client
                    .request(
                        g,
                        "account/login/cancel",
                        json!({"loginId":key(&p,"loginId")?}),
                    )
                    .await
            };
        }
        let t = key(&p, "threadId")?;
        let thread = self.thread(&t).await?;
        match action {
            "acknowledge" | "reconcile" => self.reconcile(thread, action == "acknowledge").await,
            "compare" => self.compare(&thread, &p).await,
            "fork" | "child" => {
                let mut child = json!({"projectId":thread["projectId"],"cwd":thread["cwd"],"parentId":t,"title":p["title"],
                    "readOnly":thread["readOnly"]==true||p["readOnly"].as_bool().unwrap_or(true),"model":thread["model"],"effort":thread["effort"]});
                if action == "fork" {
                    let g = self.client.connect().await?;
                    let mut params = runs::sandbox(&child);
                    params["threadId"] = json!(key(&thread, "nativeId")
                        .map_err(|_| "Send a message before forking this conversation.")?);
                    params["excludeTurns"] = json!(true);
                    if thread["turnId"].is_string() {
                        params["lastTurnId"] = thread["turnId"].clone()
                    }
                    let fork = self.client.request(g, "thread/fork", params).await?;
                    child["nativeId"] = json!(key(&fork["thread"], "id")?);
                }
                let linked = self.store("createLinked", child).await?;
                if action == "fork" {
                    self.patch(&key(&linked, "id")?, json!({"forkTurnId":thread["turnId"]}))
                        .await?;
                }
                self.changed(&t);
                Ok(linked)
            }
            "skills" => {
                let g = self.client.connect().await?;
                let result = self
                    .client
                    .request(g, "skills/list", json!({"cwds":[thread["cwd"]]}))
                    .await?;
                Ok(result["data"][0]["skills"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into())
            }
            "goal" if p["op"] == "set" || p["op"] == "resume" => {
                let (objective, budget) = if p["op"] == "resume" {
                    (
                        key(&thread["goal"], "objective")?,
                        thread["goal"]["tokenBudget"].clone(),
                    )
                } else {
                    (key(&p, "objective")?, p["tokenBudget"].clone())
                };
                if budget.as_i64().is_none_or(|n| n <= 0) {
                    return Err("Choose a positive token budget.".into());
                }
                self.send(
                    json!({"threadId":t,"goalOp":p["op"],"text":objective,"tokenBudget":budget}),
                    false,
                )
                .await
            }
            "compact" | "goal" => {
                let native = key(&thread, "nativeId").map_err(|_| "Start a conversation first.")?;
                let (g, _) = self.connect(false).await?;
                let mut params = json!({"threadId":native});
                if action == "compact" {
                    if self.live.lock().await.contains_key(&t) {
                        return Err("Finish this turn before compacting.".into());
                    }
                    let mut resume = runs::sandbox(&thread);
                    resume["threadId"] = json!(native);
                    resume["excludeTurns"] = json!(true);
                    self.client.request(g, "thread/resume", resume).await?;
                    return self.client.request(g, "thread/compact/start", params).await;
                }
                let method = match p["op"].as_str() {
                    Some("pause") => {
                        params["status"] = json!("paused");
                        params["origin"] = json!("user");
                        "thread/goal/set"
                    }
                    Some("get") => "thread/goal/get",
                    Some("clear") => {
                        params["origin"] = json!("user");
                        "thread/goal/clear"
                    }
                    _ => return Err("Invalid goal action.".into()),
                };
                let result = self.client.request(g, method, params).await?;
                let goal = result["goal"].clone();
                self.patch(&t, json!({"goal":goal})).await?;
                if p["op"] != "get" {
                    let mut live = self.live.lock().await;
                    if let Some(r) = live.get_mut(&t).filter(|r| r.goal) {
                        r.goal = false;
                        if r.turn.is_none() {
                            let id = r.id.clone();
                            drop(live);
                            self.finish(&t, &id, "stopped", None).await?;
                        }
                    }
                }
                Ok(goal)
            }
            _ => Err("Unknown control.".into()),
        }
    }
}
