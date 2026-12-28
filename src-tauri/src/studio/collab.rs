//! Session-local grants. Neither task prompts nor Blender state can grant access.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Assignment {
    task: String,
    role: String,
    objects: Vec<u64>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Grants {
    pub live: bool,
    guests: Vec<String>,
    protected: Vec<u64>,
    #[serde(default)]
    assignments: Vec<Assignment>,
    epoch: String,
}

#[derive(Default)]
pub(super) struct Collaboration {
    ticket: Value,
    grants: Grants,
    active: Option<Value>,
    presence: Vec<Value>,
    pub revision: u64,
}

impl Collaboration {
    pub fn admits(&self, actor: &str) -> bool {
        self.grants.guests.iter().any(|id| id == actor)
    }

    pub(super) fn epoch(&self) -> &str {
        &self.grants.epoch
    }

    pub fn scene(&mut self, ticket: &Value) {
        if self.ticket != *ticket || self.grants.epoch.is_empty() {
            self.ticket = ticket.clone();
            self.presence.clear();
            self.active = None;
            self.grants = Grants {
                epoch: Uuid::new_v4().to_string(),
                ..Default::default()
            };
            self.revision += 1;
        }
    }

    fn focus(&mut self, actor: &str, cmd: &Value, proposed: bool) {
        self.presence.retain(|p| p["actor"] != actor);
        self.presence.push(json!({
            "proposed":proposed,
            "detail":cmd["params"]["action"].as_str().or(cmd["edit"]["kind"].as_str()).or(cmd["tool"].as_str()),
            "actor":actor, "op":cmd["op"], "uid":cmd["uid"].as_u64().unwrap_or(0),
            "name":cmd["name"].as_str().unwrap_or("Scene"), "angle":cmd["angle"],
            "at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()
        }));
        self.revision += 1;
    }

    pub fn describe(&self) -> Value {
        let mut state = json!(self.grants);
        state["presence"] = json!(self.presence);
        if let Some(active) = &self.active {
            state["active"] = active.clone();
        }
        state
    }

    pub(super) fn update(&mut self, link: &Link, payload: Value) -> Result<()> {
        let mut grants: Grants = serde_json::from_value(payload)?;
        ensure!(
            self.grants.epoch == grants.epoch,
            "Studio permissions changed. Refresh first."
        );
        ensure!(
            grants.guests.len() <= 8
                && grants
                    .guests
                    .iter()
                    .all(|id| !id.is_empty() && id.len() <= 128 && id != &link.owner),
            "Invalid guest list."
        );
        ensure!(
            grants.protected.len() <= 4096,
            "Too many protected objects."
        );
        let mut tasks = std::collections::HashSet::new();
        let mut claimed = std::collections::HashSet::new();
        for assignment in &grants.assignments {
            ensure!(
                (assignment.task == link.owner || grants.guests.contains(&assignment.task))
                    && tasks.insert(&assignment.task)
                    && !assignment.role.trim().is_empty()
                    && assignment.role.len() <= 96
                    && !assignment.role.chars().any(char::is_control),
                "Choose one role per linked task."
            );
            ensure!(
                assignment
                    .objects
                    .iter()
                    .all(|id| *id > 0 && claimed.insert(*id))
                    && claimed.len() <= 4096,
                "Each object can be assigned to one task."
            );
        }
        grants.epoch = Uuid::new_v4().to_string();
        // The Blender main thread checks this just before mutation. Revocation
        // does not need to acquire the command lock or wait for an export.
        let temp = link.path("grant.part");
        fs::write(
            &temp,
            if grants.live {
                grants.epoch.as_str()
            } else {
                ""
            },
        )?;
        fs::rename(temp, link.path("grant"))?;
        self.presence
            .retain(|p| p["actor"] == link.owner || grants.guests.iter().any(|g| p["actor"] == *g));
        self.grants = grants;
        self.revision += 1;
        Ok(())
    }
}

impl Link {
    pub(super) fn admits(&self, thread: &str) -> bool {
        self.owner == thread || self.collab.lock().unwrap().admits(thread)
    }

    pub(super) fn configure(&self, payload: Value) -> Result<Value> {
        self.preflight(&payload)?;
        let start_live = {
            let state = self.collab.lock().unwrap();
            ensure!(
                payload["epoch"] == state.grants.epoch,
                "Studio permissions changed. Refresh first."
            );
            payload["live"] == true && !state.grants.live
        };
        if start_live {
            self.checkpoint(&payload, "Before live edits", true, None)?;
        }
        self.collab.lock().unwrap().update(self, payload)?;
        self.status(&Value::Null, false)
    }

    pub(super) fn authorize(&self, actor: &str, cmd: &Value) -> Result<Activity<'_>> {
        let mut state = self.collab.lock().unwrap();
        ensure!(
            actor == self.owner || state.admits(actor),
            "Task no longer has access."
        );
        ensure!(state.ticket == cmd["ticket"], "Blender scene changed.");
        if cmd["op"] == "edit" {
            let grants = &state.grants;
            ensure!(
                grants.live && cmd["epoch"] == grants.epoch,
                "Live edits paused or permissions changed. Inspect again."
            );
            let uid = cmd["uid"].as_u64().context("Missing object ID.")?;
            ensure!(
                !grants.protected.contains(&uid),
                "This object is protected. Propose an edit instead."
            );
            ensure!(
                !grants
                    .assignments
                    .iter()
                    .any(|a| a.task != actor && a.objects.contains(&uid)),
                "Another specialist owns this object. Propose an edit instead."
            );
        }
        state.active = Some(json!({"actor":actor, "name":cmd["name"].as_str().unwrap_or("Scene")}));
        state.focus(actor, cmd, false);
        Ok(Activity(self))
    }
}

pub(super) struct Activity<'a>(&'a Link);

impl Drop for Activity<'_> {
    fn drop(&mut self) {
        let mut state = self.0.collab.lock().unwrap();
        state.active = None;
        state.revision += 1;
    }
}

// Proposed actions also have a real target even though they do not execute.
pub(crate) fn proposed(actor: &str, cmd: &Value) {
    let Some(link) = ACTIVE.lock().unwrap().clone() else {
        return;
    };
    let mut state = link.collab.lock().unwrap();
    if cmd["session"] == link.id
        && cmd["ticket"] == state.ticket
        && (actor == link.owner || state.admits(actor))
    {
        state.focus(actor, cmd, true);
    }
}

/// Agent callers have no access to the desktop dispatcher. Queue only their
/// Blender operations. The owner can always pause, revoke or inspect in parallel.
pub(crate) async fn agent(thread: &str, payload: Value) -> Result<Value, String> {
    let link = ACTIVE
        .lock()
        .unwrap()
        .clone()
        .ok_or("No Blender session.")?;
    if !link.admits(thread) {
        return Err("This task is not linked to Blender.".into());
    }
    let actor = thread.to_string();
    let read = payload["op"] == "status";
    let permit = if read {
        None
    } else {
        Some(link.queue.clone().lock_owned().await)
    };
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let _permit = permit;
        let result = if read {
            let mut scene = link.status(&Value::Null, false)?;
            if actor == link.owner {
                scene["scriptReporter"] = link.feed.lock().unwrap().reporter(&scene["ticket"]);
            }
            scene
        } else {
            ensure!(payload["session"] == link.id, "Session changed.");
            ensure!(
                matches!(
                    payload["op"].as_str(),
                    Some("edit" | "view" | "details" | "diagnose" | "study")
                ),
                "Unsupported agent operation."
            );
            link.command(payload, Some(&actor))?
        };
        ensure!(
            !link.path("stop").exists() && link.admits(&actor),
            "Studio access ended."
        );
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}
