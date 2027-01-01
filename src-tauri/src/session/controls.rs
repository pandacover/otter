use super::*;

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
            for model in &mut models {
                speed::normalize(model);
            }
            if let Ok(v) = self
                .client
                .request(g, "account/rateLimits/read", json!({}))
                .await
            {
                limits = v["rateLimits"].clone()
            }
        }
        let (requirements, collaboration) = tokio::join!(
            self.client.request(g, "configRequirements/read", json!({})),
            self.client.request(g, "collaborationMode/list", json!({})),
        );
        if self.generation.load(Ordering::Acquire) != g {
            return Err("Codex disconnected during setup.".into());
        }
        let rules = requirements
            .ok()
            .and_then(|r| r.get("requirements").cloned());
        let modes = collaboration.ok().unwrap_or_default();
        let plan = modes["data"].as_array().is_some_and(|items| {
            ["plan", "default"]
                .iter()
                .all(|mode| items.iter().any(|m| m["mode"] == *mode))
        });
        let identity = json!({"account":account,"version":self.client.version(),"connected":true,"models":models,"rateLimits":limits,
            "permissionBlocks":permissions::restrictions(rules.as_ref().unwrap_or(&Value::Null)),
            "policyKnown":rules.is_some(),"planAvailable":plan});
        *self.identity.lock().await = identity.clone();
        self.emit(json!({"kind":"account"}));
        Ok((g, identity))
    }

    // Start with the goal paused. Codex must see turn/start with this turn's
    // permissions and model before it can start autonomous goal turns.
    pub(super) async fn prepare_goal(&self, g: u64, t: &str, native: &str, p: &Value) -> R<Value> {
        if p["goalOp"] == "resume" {
            return Ok(json!([]));
        }
        let current = self
            .client
            .request(g, "thread/goal/get", json!({"threadId":native}))
            .await?;
        if !current["goal"].is_null() {
            self.client
                .request(g, "thread/goal/clear", json!({"threadId":native}))
                .await?;
        }
        let objective = key(p, "text")?;
        let mut params = json!({"threadId":native,"status":"paused","objective":objective});
        if !p["tokenBudget"].is_null() {
            params["tokenBudget"] = p["tokenBudget"].clone();
        }
        let result = self.client.request(g, "thread/goal/set", params).await?;
        self.patch(t, json!({"goal":result["goal"]})).await?;
        Ok(json!([{"type":"text","text":format!(
            "This thread's goal is already set. Do not call create_goal. Start working on it now: {objective}"
        )}]))
    }

    async fn fork(&self, thread: &Value, p: &Value) -> R<Value> {
        let t = key(thread, "id")?;
        let mode = permissions::mode(thread);
        let mut child = json!({"projectId":thread["projectId"],"cwd":thread["cwd"],"parentId":t,"title":p["title"],
            "readOnly":thread["readOnly"],"permission":mode,"plan":thread["plan"]==true,"model":thread["model"],"effort":thread["effort"],"serviceTier":thread["serviceTier"]});
        let turn = thread["turnId"].as_str();
        let (g, identity) = self.connect(false).await?;
        permissions::check(&child, &identity)?;
        let mut params = runs::sandbox(&child);
        params["threadId"] = json!(key(thread, "nativeId")
            .map_err(|_| "Send a message before forking this conversation.")?);
        params["excludeTurns"] = json!(true);
        if let Some(turn) = turn {
            params["lastTurnId"] = json!(turn);
        }
        let result = self.client.request(g, "thread/fork", params).await?;
        runs::verify_scope(&result, &child)?;
        child["nativeId"] = json!(key(&result["thread"], "id")?);
        child["forkTurnId"] = json!(turn);
        let linked = self.store("createLinked", child).await?;
        self.changed(&t);
        Ok(linked)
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
        if branch::rewinding(&t) {
            return Err("Wait for this task to finish rewinding.".into());
        }
        let thread = self.thread(&t).await?;
        match action {
            "fork" => self.fork(&thread, &p).await,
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
                if !budget.is_null() && budget.as_i64().is_none_or(|n| n <= 0) {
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
                let (g, identity) = self.connect(false).await?;
                let mut params = json!({"threadId":native});
                if action == "compact" {
                    permissions::check(&thread, &identity)?;
                    if self.live.lock().await.contains_key(&t) || branch::rewinding(&t) {
                        return Err("Finish this turn before compacting.".into());
                    }
                    let mut resume = runs::sandbox(&thread);
                    resume["threadId"] = json!(native);
                    resume["excludeTurns"] = json!(true);
                    let session = self.client.request(g, "thread/resume", resume).await?;
                    if session["thread"]["id"] != native {
                        return Err("Codex resumed a different thread.".into());
                    }
                    runs::verify_scope(&session, &thread)?;
                    return self.client.request(g, "thread/compact/start", params).await;
                }
                let method = match p["op"].as_str() {
                    Some("pause") => {
                        params["status"] = json!("paused");
                        "thread/goal/set"
                    }
                    Some("get") => "thread/goal/get",
                    Some("clear") => "thread/goal/clear",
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
