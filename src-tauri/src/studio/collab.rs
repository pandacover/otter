//! The linked task owns each new scene. Guest access lasts for one scene only.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Assignment {
    task: String,
    #[serde(default)]
    role: String,
    objects: Vec<u64>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Grants {
    pub live: bool,
    #[serde(default)]
    guests: Vec<String>,
    // Legacy sharing limits only apply to explicitly invited guests.
    #[serde(default)]
    protected: Vec<u64>,
    #[serde(default)]
    assignments: Vec<Assignment>,
    epoch: String,
}

impl Grants {
    fn check_guest(&self, actor: &str, cmd: &mut Value) -> Result<()> {
        let op = cmd["op"].as_str().unwrap_or_default();
        ensure!(
            !matches!(op, "python" | "rollback"),
            "Only the owner can change the whole scene."
        );
        let blocked = self
            .assignments
            .iter()
            .filter(|a| a.task != actor)
            .flat_map(|a| &a.objects)
            .chain(&self.protected)
            .copied()
            .collect::<std::collections::HashSet<_>>();
        let targets = if op == "batch" {
            cmd["items"]
                .as_array()
                .context("Missing edits.")?
                .as_slice()
        } else {
            std::slice::from_ref(&*cmd)
        };
        ensure!(
            !targets
                .iter()
                .filter_map(|t| t["uid"].as_u64())
                .any(|uid| blocked.contains(&uid)),
            "This object is protected or assigned to another task."
        );
        // Blender also checks shared resources outside the preview.
        cmd["blocked"] = json!(blocked);
        Ok(())
    }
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

    pub fn scene(&mut self, ticket: &Value, link: &Link) -> Result<()> {
        if self.ticket == *ticket && !self.grants.epoch.is_empty() {
            return Ok(());
        }
        // Status also runs inside preflight. Publish directly without entering
        // the command queue, and leave the epoch empty on failure for a retry.
        self.ticket = ticket.clone();
        self.presence.clear();
        self.active = None;
        self.grants = Grants::default();
        ensure!(ticket.is_string(), "Missing Blender scene ticket.");
        ensure!(!link.path("stop").exists(), "Blender disconnected.");
        self.publish(
            link,
            Grants {
                live: true,
                ..Default::default()
            },
        )
    }

    fn focus(&mut self, actor: &str, cmd: &Value) {
        self.presence.retain(|p| p["actor"] != actor);
        self.presence.push(json!({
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
        let grants: Grants = serde_json::from_value(payload)?;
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
        self.publish(link, grants)
    }

    fn publish(&mut self, link: &Link, mut grants: Grants) -> Result<()> {
        if self.grants.epoch.is_empty() || self.grants.guests != grants.guests {
            // Blender consumes this file to prune background streams and locks.
            let members = link.path("members.part");
            fs::write(
                &members,
                serde_json::to_vec(&json!({
                    "ticket": self.ticket, "members": grants.guests.iter().chain([&link.owner]).collect::<Vec<_>>()
                }))?,
            )?;
            fs::rename(members, link.path("members.json"))?;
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

pub(super) fn writes(op: &str) -> bool {
    matches!(op, "edit" | "batch" | "create" | "python" | "rollback")
}

fn direct_control(op: &str) -> bool {
    matches!(op, "select" | "frame" | "color")
}

impl Link {
    pub(super) fn admits(&self, thread: &str) -> bool {
        self.owner == thread || self.collab.lock().unwrap().admits(thread)
    }

    pub(super) fn configure(&self, payload: Value) -> Result<Value> {
        self.preflight(&payload)?;
        self.collab.lock().unwrap().update(self, payload)?;
        self.status(&Value::Null, false)
    }

    pub(super) fn authorize(&self, actor: &str, cmd: &mut Value) -> Result<Activity<'_>> {
        let mut state = self.collab.lock().unwrap();
        ensure!(
            actor == self.owner || state.admits(actor),
            "Task no longer has access."
        );
        ensure!(state.ticket == cmd["ticket"], "Blender scene changed.");
        let op = cmd["op"].as_str().unwrap_or_default();
        if writes(op)
            || direct_control(op)
            || (op == "lock" && cmd["params"]["action"] == "acquire")
        {
            let grants = &state.grants;
            ensure!(
                grants.live && cmd["epoch"] == grants.epoch,
                "Live edits paused or permissions changed. Inspect again."
            );
            if actor != self.owner {
                grants.check_guest(actor, cmd)?;
            }
        }
        state.active = Some(json!({"actor":actor, "name":cmd["name"].as_str().unwrap_or("Scene")}));
        state.focus(actor, cmd);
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

/// Agent callers have no access to the desktop dispatcher. Queue only their
/// Blender operations. The owner can always pause, revoke or inspect in parallel.
#[cfg(test)]
pub(crate) async fn agent(thread: &str, payload: Value) -> Result<Value, String> {
    agent_in(thread, payload, Path::new("."), false).await
}

pub(crate) async fn agent_in(
    thread: &str,
    mut payload: Value,
    root: &Path,
    full: bool,
) -> Result<Value, String> {
    let root = root.to_owned();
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
    // Pin direct controls before they wait in the queue. A pause or scene
    // switch must still invalidate commands that arrived without an epoch.
    if payload["epoch"].is_null() && payload["op"].as_str().is_some_and(direct_control) {
        payload["epoch"] = json!(link.collab.lock().unwrap().epoch());
    }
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
            ensure!(link.admits(&actor), "Studio access ended.");
            match payload["op"].as_str().unwrap_or_default() {
                "godot" => gameplay::agent(&link, &payload, &root, full)?,
                "checkpoint" => {
                    // Restoring can replace the link with a fresh session.
                    return visuals::checkpoint(&link, &payload, &actor);
                }
                "reference" => {
                    let path = payload["params"]["path"]
                        .as_str()
                        .context("Supply a reference path.")?;
                    let root = root.canonicalize()?;
                    let media = root.join(path).canonicalize()?;
                    ensure!(
                        media.is_file() && (full || media.starts_with(&root)),
                        "Choose a media file inside the task workspace."
                    );
                    payload["actor"] = json!(actor);
                    media::agent(&link, &payload, &media)?
                }
                "python" => {
                    ensure!(
                        full && link.owner == actor,
                        "Python requires the full-access owner."
                    );
                    link.command(payload, Some(&actor))?
                }
                "select" | "frame" | "color" | "edit" | "view" | "details" | "diagnose"
                | "study" | "stream" | "motion" | "batch" | "create" | "lock" => {
                    link.command(payload, Some(&actor))?
                }
                _ => bail!("Unsupported agent operation."),
            }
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
