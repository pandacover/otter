use super::*;

// Keep shutdown aware of worktree preparation until the runs are admitted.
struct Preparation(&'static AtomicUsize);

impl Drop for Preparation {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl Engine {
    pub(super) async fn compare(&'static self, thread: &Value, p: &Value) -> R<Value> {
        let text = key(p, "text")?;
        if text.len() > 2 * 1024 * 1024 {
            return Err("Message exceeds 2 MiB.".into());
        }
        if thread["readOnly"] == true
            || thread["permissionLocked"] == true
            || thread["archived"] == true
        {
            return Err("Start a comparison in a writable, unarchived project.".into());
        }
        let sides = match p["side"].as_str() {
            Some("A") => vec!["A"],
            Some("B") => vec!["B"],
            None => vec!["A", "B"],
            _ => return Err("Unknown comparison side.".into()),
        };
        let (_, identity) = self.connect(false).await?;
        permissions::check(thread, &identity)?;
        for side in &sides {
            let model = key(p, &format!("model{side}"))?;
            runs::validate(&json!({"model":model}), &identity)?;
        }
        self.reserved.fetch_add(1, Ordering::Release);
        let _preparing = Preparation(&self.reserved);
        let mut base = key(p, "base")?;
        let mut results = vec![];
        let mut prepared = vec![];
        for (index, side) in sides.into_iter().enumerate() {
            let branch = format!("zero/compare-{}-{side}", &uid()[..12]);
            let mut result = json!({"side":side,"branch":branch,"started":false});
            let mut request = json!({"cwd":thread["cwd"],"branch":branch,"base":base});
            let create = async {
                let preview = self.git("worktreePreview",request.clone()).await?;
                base = key(&preview,"base")?;
                result["base"] = json!(base);
                result["destination"] = preview["path"].clone();
                request["token"] = preview["token"].clone();
                let checkout = self.git("worktree",request).await?;
                result["path"] = checkout["path"].clone();
                if checkout["base"] != base {return Err("Worktree base changed. Inspect the checkout.".to_owned())}
                let child = self.store("createLinked",json!({"parentId":thread["id"],"projectId":thread["projectId"],"cwd":checkout["path"],
                    "title":format!("Approach {side}"),"model":p[format!("model{side}")],"permission":permissions::mode(thread),"plan":thread["plan"]==true})).await?;
                result["threadId"] = child["id"].clone();
                self.changed("");
                Ok(child)
            }.await;
            match create {
                Ok(child) => prepared.push((index, child)),
                Err(err) => result["error"] = json!(err),
            }
            results.push(result);
        }
        // Keep the two independent results, even if one launch failed.
        let mut launches = Vec::new();
        for (i, child) in prepared {
            let body = json!({"threadId":child["id"],"text":text,"permission":child["permission"],"plan":child["plan"]});
            launches.push((i, tauri::async_runtime::spawn(self.send(body, false))));
        }
        for (i, launch) in launches {
            match launch.await.msg().and_then(|v| v) {
                Ok(_) => results[i]["started"] = json!(true),
                Err(err) => {
                    // Preserve the prompt for an explicit retry when admission
                    // failed before a run or message was ever recorded.
                    let id = key(&results[i], "threadId")?;
                    let prompt = text.clone();
                    let saved = self.db(move |s|s.db.execute(
                        "UPDATE threads SET draft=?,revision=revision+1 WHERE id=? AND revision=0
                         AND status='idle' AND draft='' AND NOT EXISTS(SELECT 1 FROM runs WHERE thread=threads.id)",
                        params![prompt,id]).msg()).await;
                    if matches!(saved, Ok(1)) {
                        self.changed("");
                    }
                    results[i]["error"] = json!(err);
                }
            }
        }
        Ok(json!({"base":base,"results":results}))
    }
}
