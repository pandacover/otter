//! Task-local, full .blend checkpoints. Only host-resolved IDs become paths.
//! The desktop and zero_blender share list/show/save/restore. List is metadata
//! only for agents. Show, save and restore may include one raw base64 PNG.
//! Relative asset paths are remapped into the final directory. External files
//! still have to be available when Blender reopens the copy.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;

const RECENT: usize = 15;
// Protect the target and outgoing copy across the two Blender exchanges.
// Do not hold the collaboration lock while Blender works. Pause must stay live.
static RESTORE: Mutex<()> = Mutex::new(());

struct Rollback {
    epoch: String,
    in_place: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Version {
    pub(super) id: Uuid,
    name: String,
    created: u64,
    pub(super) file: String,
    scene: String,
    frame: i64,
    bytes: u64,
    automatic: bool,
    parent: Option<Uuid>,
    #[serde(default)]
    mergeable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    // A scope digest links the immutable scene to its editable project decisions.
    #[serde(default, skip_serializing)]
    library: Option<String>,
    // Only used for an authorized recovery save. Never persist a grant.
    #[serde(skip)]
    rollback: Option<Rollback>,
}

fn origin(link: &Link, scene: &Value) -> Option<String> {
    let source = scene["source"].as_str().filter(|s| !s.is_empty())?;
    Some(format!("{}-{source}", link.id))
}

// Capture failures must not make a complete .blend unusable. Cap the size
// independently of general-purpose agent views (currently 288px square).
fn thumbnail(png: String) -> Option<String> {
    if png.len() > 512 * 1024 || !png.starts_with("iVBORw0KGgo") {
        return None;
    }
    let data = STANDARD.decode(&png).ok()?;
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    (data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && (1..=512).contains(&width)
        && (1..=512).contains(&height)
        && data.ends_with(b"IEND\xaeB\x60\x82"))
    .then_some(png)
}

#[cfg(test)]
pub(super) static TEST_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

fn root(owner: &str) -> Result<PathBuf> {
    // Real task IDs are UUIDs. Do not interpret task names as paths.
    #[cfg(not(test))]
    let dir = APP
        .get()
        .context("Studio not initialized.")?
        .state::<crate::Desktop>()
        .dir
        .clone();
    #[cfg(test)]
    let dir = TEST_ROOT
        .lock()
        .unwrap()
        .clone()
        .context("No fixture storage.")?;
    ensure!(
        !owner.is_empty()
            && owner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "Invalid task."
    );
    Ok(dir.join("studio").join("checkpoints").join(owner))
}

fn read(dir: &Path, id: Uuid) -> Result<Version> {
    let base = dir.join(id.to_string());
    let scene = fs::symlink_metadata(base.join("scene.blend"))?;
    ensure!(
        fs::symlink_metadata(&base)?.is_dir() && scene.is_file(),
        "Invalid checkpoint path."
    );
    let mut doc = read_json(&base.join("version.json"))?;
    let preview = doc
        .as_object_mut()
        .context("Invalid checkpoint.")?
        .remove("preview");
    let mut version: Version = serde_json::from_value(doc)?;
    if let Some(Value::String(png)) = preview {
        version.preview = Some(png);
    }
    ensure!(
        version.id == id && version.bytes > 0 && scene.len() == version.bytes,
        "Incomplete Blender checkpoint."
    );
    Ok(version)
}

fn list(dir: &Path) -> Result<Vec<Version>> {
    let mut entries = Vec::new();
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) {
                if let Ok(mut version) = read(dir, id) {
                    version.preview = None;
                    entries.push(version);
                }
            }
        }
    }
    entries.sort_unstable_by_key(|v| std::cmp::Reverse(v.created));
    Ok(entries)
}

// Decision changes live in the catalog. Join them on demand, loading each
// project only once and never making a damaged catalog block scene recovery.
#[derive(Default)]
struct Preferences(HashMap<String, HashMap<Uuid, Value>>);

impl Preferences {
    fn describe(&mut self, owner: &str, version: &Version) -> Value {
        let mut row = json!(version);
        if let Some(scope) = &version.library {
            let decisions = self
                .0
                .entry(scope.clone())
                .or_insert_with(|| visuals::decisions(owner, scope).unwrap_or_default());
            if let Some(design) = decisions.get(&version.id) {
                row["design"] = design["id"].clone();
                for key in ["label", "status", "note", "recordedBy"] {
                    row[key] = design[key].clone();
                }
            }
        }
        row
    }
}

fn history(owner: &str, dir: &Path, gallery: bool) -> Result<Vec<Value>> {
    let mut preferences = Preferences::default();
    let versions = list(dir)?;
    let parents = versions.iter().map(|v| (v.id, v.parent)).collect();
    let mut rows = Vec::with_capacity(versions.len());
    for mut version in versions {
        // Agents get metadata only. Even the desktop gallery loads thumbnails
        // lazily after its first page.
        if gallery && rows.len() < RECENT {
            if let Ok(saved) = read(dir, version.id) {
                version.preview = saved.preview.and_then(thumbnail);
            }
        }
        let mut row = preferences.describe(owner, &version);
        if let Some(parent) = version.parent {
            row["ancestry"] = json!(lineage(&parents, parent));
        }
        rows.push(row);
    }
    Ok(rows)
}

pub(super) fn versions(owner: &str) -> Result<Value> {
    Ok(Value::Array(history(owner, &root(owner)?, true)?))
}

fn select(owner: &str, dir: &Path, params: &Value) -> Result<Uuid> {
    if !params["version"].is_null() {
        return serde_json::from_value(params["version"].clone())
            .context("Choose a checkpoint from list.");
    }
    let query = visuals::query(params).context("Choose a checkpoint ID or search query.")?;
    let mut rows = history(owner, dir, false)?;
    visuals::search(&mut rows, &query);
    let best = rows.first().context("No matching Studio checkpoint.")?;
    Ok(serde_json::from_value(best["id"].clone())?)
}

fn show(owner: &str, dir: &Path, id: Uuid) -> Result<(Version, Value)> {
    let mut version = read(dir, id)?;
    let png = version.preview.take().and_then(thumbnail);
    let mut result = Preferences::default().describe(owner, &version);
    if let Some(png) = png {
        result["png"] = json!(png);
    }
    Ok((version, result))
}

// Keep a design's scene past the automatic rotation window. Only the
// project digest is stored here, never a client path or a copy of its vote.
pub(super) fn link_design(owner: &str, id: Uuid, scope: &str, use_preview: bool) -> Result<Value> {
    let _guard = RESTORE
        .try_lock()
        .map_err(|_| anyhow!("Another checkpoint operation is in progress."))?;
    let dir = root(owner)?;
    let version = read(&dir, id)?;
    let mut source = json!({"file":version.file, "scene":version.scene, "frame":version.frame});
    if use_preview {
        source["png"] = json!(version
            .preview
            .and_then(thumbnail)
            .context("This checkpoint has no saved image.")?);
    }
    if version.automatic || version.library.as_deref() != Some(scope) {
        let path = dir.join(id.to_string()).join("version.json");
        let mut manifest = read_json(&path)?;
        manifest["library"] = json!(scope);
        manifest["automatic"] = json!(false);
        memory::persist(&path, manifest)?;
    }
    Ok(source)
}

fn remove_files(dir: &Path, id: Uuid) -> Result<()> {
    let base = dir.join(id.to_string());
    fs::remove_file(base.join("scene.blend"))?;
    if base.join("merge.json").try_exists()? {
        fs::remove_file(base.join("merge.json"))?;
    }
    fs::remove_file(base.join("version.json"))?;
    fs::remove_dir(base)?;
    Ok(())
}

pub(super) fn delete(owner: &str, payload: &Value) -> Result<Value> {
    let _guard = RESTORE
        .try_lock()
        .map_err(|_| anyhow!("Wait for checkpoint restore to finish."))?;
    let dir = root(owner)?;
    let id: Uuid = serde_json::from_value(payload["version"].clone())?;
    read(&dir, id)?;
    remove_files(&dir, id)?;
    Ok(json!({"deleted":true}))
}

pub(super) fn open(owner: &str, payload: &Value, link: Option<&Link>) -> Result<Value> {
    let dir = root(owner)?;
    let params = &payload["params"];
    let target = match params["action"].as_str() {
        // Browsing older thumbnails also works while detached.
        Some("show") => return Ok(show(owner, &dir, select(owner, &dir, params)?)?.1),
        Some("restore") => {
            if let Some(link) = link {
                return agent(link, payload, owner);
            }
            params
        }
        None => payload,
        _ => bail!("Unknown checkpoint action."),
    };
    let _permit = if let Some(link) = link {
        link.check(owner, payload["session"].as_str().unwrap_or_default())?;
        Some(link.queue.blocking_lock())
    } else {
        None
    };
    let _guard = RESTORE
        .try_lock()
        .map_err(|_| anyhow!("Another checkpoint operation is in progress."))?;
    let id = select(owner, &dir, target)?;
    if let Some(link) = link {
        read(&dir, id)?;
        ensure!(
            link.preflight(payload)?["headless"] == true,
            "Restore into a background session to preserve the desktop window."
        );
        // An explicit branch always gets a fresh background worker. Publish
        // the outgoing scene under the same pending guard as the link swap.
        return link.checkpoint(payload, "Before opening another version", true, Some(id));
    }
    ensure!(
        payload.get("session").is_none(),
        "Studio disconnected. Reopen the checkpoint list."
    );
    start_branch(owner, id, None)
}

/// Desktop and native tool share one owner check, lookup and restore path.
/// A new branch returns phase=starting. In-place restore returns a fresh ticket.
pub(super) fn agent(link: &Link, payload: &Value, actor: &str) -> Result<Value> {
    link.check(actor, payload["session"].as_str().unwrap_or_default())?;
    let current = link.preflight(payload)?;
    let params = &payload["params"];
    let dir = root(actor)?;
    match params["action"].as_str().unwrap_or("list") {
        "list" => {
            let mut rows = history(actor, &dir, false)?;
            if let Some(query) = visuals::query(params) {
                visuals::search(&mut rows, &query);
            }
            Ok(json!({"versions":rows}))
        }
        "save" => {
            let name = params["name"]
                .as_str()
                .or_else(|| params["label"].as_str())
                .unwrap_or("Studio checkpoint");
            let saved = link.checkpoint(payload, name, false, None)?;
            let id = serde_json::from_value(saved["id"].clone())?;
            Ok(show(actor, &dir, id)?.1)
        }
        "show" => Ok(show(actor, &dir, select(actor, &dir, params)?)?.1),
        "restore" => {
            // collab::agent_in already holds the agent's permit.
            let _permit = (payload["op"] != "checkpoint").then(|| link.queue.blocking_lock());
            let _guard = RESTORE
                .try_lock()
                .map_err(|_| anyhow!("Another checkpoint operation is in progress."))?;
            let id = select(actor, &dir, params)?;
            let (version, mut result) = show(actor, &dir, id)?;
            restore(link, payload, &current, &version, &mut result)?;
            Ok(result)
        }
        _ => bail!("Use list, show, save or restore."),
    }
}

fn restore(
    link: &Link,
    payload: &Value,
    current: &Value,
    version: &Version,
    result: &mut Value,
) -> Result<()> {
    let owner = &link.owner;
    let epoch = payload["epoch"]
        .as_str()
        .context("Inspect the live scene first.")?;
    let mut command = json!({
        "op":"rollback", "ticket":payload["ticket"], "scene":payload["scene"],
        "file":payload["file"], "epoch":epoch,
    });
    // Check ownership and the live epoch before
    // creating a recovery file. exchange checks again on the actual mutation.
    drop(link.authorize(owner, &mut command)?);
    let headless = current["headless"] == true;
    // A different base needs a new Link for correct merge ancestry. A
    // desktop window may contain unrelated unsaved work. In either case
    // open a background branch without ever loading into a user's window.
    let in_place = headless && (version.parent == link.parent || Some(version.id) == link.parent);
    if !in_place {
        let mut locks = command.clone();
        locks["op"] = json!("lock");
        locks["params"] = json!({"action":"list"});
        let state = link.command(locks, Some(owner))?;
        ensure!(
            state["locks"]
                .as_array()
                .is_some_and(|locks| locks.iter().all(|l| l["mine"] == true)),
            "A collaborator holds a Blender lock."
        );
    }

    // Publishing the outgoing .blend must succeed before any load. The
    // requested target is pinned even when it is the oldest recovery.
    let saved = link.save(
        payload,
        "Before rollback",
        true,
        Some(version.id),
        Some(Rollback {
            epoch: epoch.to_owned(),
            in_place,
        }),
    )?;
    result["recovery"] = saved["recovery"].clone();
    if !in_place {
        result["phase"] = saved["phase"].clone();
        result["parentVersion"] = saved["parentVersion"].clone();
        result["session"] = saved["session"].clone();
        result["desktopPreserved"] = json!(!headless);
        result["live"] = json!(false);
        return Ok(());
    }

    let same = version.origin.is_some()
        && version.origin == origin(link, current)
        && current["scene"] == version.scene
        && current["file"] == version.file;
    let source = root(owner)?
        .join(version.id.to_string())
        .join("scene.blend");
    command["restorePath"] = json!(source);
    command["sourceFile"] = json!(version.file);
    command["sourceId"] = json!(version.source_id());
    command["restoreBytes"] = json!(version.bytes);
    command["sameSource"] = json!(same);
    ensure!(saved["command"].is_string(), "Missing recovery receipt.");
    command["after"] = saved["command"].clone();
    let updated = link.command(command, Some(owner))?;
    ensure!(
        updated["feedback"]["restored"] == true
            && updated["ticket"].is_string()
            && updated["ticket"] != current["ticket"],
        "Could not confirm rollback. Inspect the scene before repeating this action."
    );
    remember_active(&root(owner)?, version.id);
    result["restored"] = json!(true);
    result["session"] = updated["session"].clone();
    result["ticket"] = updated["ticket"].clone();
    if let Some(error) = updated["feedback"].get("syncError") {
        result["syncError"] = error.clone();
    }
    // Session policy initializes access for the new scene ticket.
    result["live"] = updated["collab"]["live"].clone();
    Ok(())
}

// The latest file can be the pre-restore backup. Reopening must follow the
// version that is actually in use, even if there are no further edits.
fn remember_active(dir: &Path, id: Uuid) {
    if let Err(error) = memory::persist(&dir.join("active.json"), json!({"id":id})) {
        tracing::warn!(%error, "Could not record the active Studio version");
    }
}

fn start_branch(owner: &str, id: Uuid, previous: Option<&Link>) -> Result<Value> {
    let dir = root(owner)?;
    let version = read(&dir, id)?;
    let source = dir.join(id.to_string()).join("scene.blend");
    let mut branch = start_session(
        owner,
        "background",
        Some(source),
        None,
        Some(&version),
        previous,
    )?;
    remember_active(&dir, id);
    branch["parentVersion"] = json!(id);
    Ok(branch)
}

/// Session recovery already determined the old worker is gone. Keep its
/// identity for start_session's atomic comparison against the active slot.
pub(super) fn resume_latest(owner: &str, previous: Option<&Link>) -> Result<Option<Value>> {
    let _guard = RESTORE
        .try_lock()
        .map_err(|_| anyhow!("Another checkpoint operation is in progress."))?;
    let dir = root(owner)?;
    if let Some(id) = read_json(&dir.join("active.json"))
        .ok()
        .and_then(|entry| serde_json::from_value(entry["id"].clone()).ok())
        .filter(|id| read(&dir, *id).is_ok())
    {
        return start_branch(owner, id, previous).map(Some);
    }
    let Some(latest) = list(&dir)?.into_iter().next() else {
        return Ok(None);
    };
    start_branch(owner, latest.id, previous).map(Some)
}

// Follow immutable branch provenance, never file names or client-supplied paths.
// A deleted ancestor ends the chain. A malformed cycle cannot hang the host.
fn lineage(parents: &HashMap<Uuid, Option<Uuid>>, mut id: Uuid) -> Vec<Uuid> {
    let mut seen = HashSet::new();
    let mut chain = Vec::new();
    while let Some(parent) = parents.get(&id) {
        if !seen.insert(id) {
            break;
        }
        chain.push(id);
        let Some(next) = parent else { break };
        id = *next;
    }
    chain
}

// A recovery can span several commands. Read newest commands first, but keep
// each batch in the order Blender applied it, even when timestamps coincide.
fn activity_changes(events: &[Value], since: u64) -> Vec<String> {
    let applied: Vec<_> = events.iter().filter(|e| e["phase"] == "applied").collect();
    let mut changes = Vec::new();
    for group in applied
        .chunk_by(|a, b| a["batch"].is_string() && a["batch"] == b["batch"])
        .rev()
    {
        if group.last().unwrap()["at"].as_u64().unwrap_or(0) < since {
            continue;
        }
        let lead = group[0];
        let (Some(detail), Some(name)) = (lead["detail"].as_str(), lead["name"].as_str()) else {
            continue;
        };
        let count = lead["batchSize"].as_u64().unwrap_or(group.len() as u64);
        let change = if count > 1 {
            let detail = detail
                .rsplit_once(" · center (")
                .filter(|(label, _)| label.contains(" · pixel ("))
                .map_or(detail, |(label, _)| label);
            let mut change = format!("{count} edits · {name} · {detail}");
            let mut seen = HashSet::from([name]);
            let others: Vec<_> = group
                .iter()
                .filter_map(|e| e["name"].as_str())
                .filter(|n| seen.insert(*n))
                .take(3)
                .collect();
            if !others.is_empty() {
                change.push_str(" + ");
                change.push_str(&others.join(", "));
            }
            change
        } else {
            format!("{detail} · {name}")
        };
        if lead["batch"].is_string() || !changes.contains(&change) {
            changes.push(change);
            if changes.len() == 3 {
                break;
            }
        }
    }
    changes
}

// Activity records carry the actual tool and target, including sculpt strokes
// and bones which the transform undo stack does not describe.
fn change_summary(link: &Link, current: &Value, frame: i64) -> String {
    let mut summary = Vec::new();
    let dirty = *link.recovery_due.lock().unwrap();
    if let Some(due) = dirty {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .saturating_sub(due.elapsed() + Duration::from_secs(1))
            .as_millis() as u64;
        if let Ok(feed) = read_json(&link.path("activity.json")) {
            if feed["ticket"] == current["ticket"] {
                if let Some(events) = feed["events"].as_array() {
                    summary = activity_changes(events, since);
                }
            }
        }
    }
    if summary.is_empty() {
        if dirty.is_some() {
            let presence = link.collab.lock().unwrap().describe();
            match presence["presence"]
                .as_array()
                .and_then(|p| p.last())
                .and_then(|p| p["op"].as_str())
            {
                Some("python") => summary.push("Blender Python".into()),
                Some("rollback") => summary.push("Restored scene".into()),
                _ => {}
            }
        }
        if let Some(cache) = link.cache.lock().unwrap().as_ref() {
            if let Some(objects) = cache.state["objects"].as_array() {
                summary.push(match objects.len() {
                    1 => "1 object".to_owned(),
                    count => format!("{count} objects"),
                });
            }
            if let Some(name) = cache.state["active"].as_str().filter(|n| !n.is_empty()) {
                summary.push(name.to_owned());
            }
        }
    }
    summary.push(format!("Frame {frame}"));
    summary.join(" · ").chars().take(512).collect()
}

impl Link {
    pub(super) fn merge_version(&self, payload: &Value) -> Result<Value> {
        ensure!(
            self.preflight(payload)?["headless"] == true,
            "Open a checkpoint in background Blender before merging."
        );
        let parent = self.parent.context("Open a branch before merging.")?;
        let incoming: Uuid = serde_json::from_value(payload["version"].clone())?;
        let dir = root(&self.owner)?;
        let versions = list(&dir)?;
        let parents = versions.iter().map(|v| (v.id, v.parent)).collect();
        let current: HashSet<_> = lineage(&parents, parent).into_iter().collect();
        let base = lineage(&parents, incoming)
            .into_iter()
            .find(|id| current.contains(id))
            .context("These branches have no saved common base.")?;
        ensure!(incoming != base, "That checkpoint is already an ancestor.");
        let manifest = |id: Uuid| dir.join(id.to_string()).join("merge.json");
        ensure!(
            manifest(incoming).is_file() && manifest(base).is_file(),
            "The common base and incoming checkpoint both need merge data. Save a new base and branch from it."
        );
        let mut command = json!({
            "op": payload["op"], "ticket": payload["ticket"], "scene": payload["scene"],
            "file": payload["file"], "basePath": manifest(base), "incomingPath": manifest(incoming)
        });
        if payload["op"] == "mergePlan" {
            let mut plan = self.command(command, None)?;
            plan["base"] = json!(base);
            return Ok(plan);
        }
        command["token"] = payload["token"].clone();
        command["choices"] = payload["choices"].clone();
        // Blender recomputes the plan inside the actual write command. A live
        // edit between preview, recovery save and commit invalidates the token.
        self.checkpoint(payload, "Before merging branches", true, None)?;
        self.command(command, None)
    }

    // Only one local worker is active. A queued recovery gets a fair turn
    // alongside agent commands, even through a continuous stream of edits.
    pub(super) fn schedule_recovery(self: &Arc<Self>) {
        static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let Some(due) = *self.recovery_due.lock().unwrap() else {
            return;
        };
        let Ok(saving) = SAVING.try_lock() else {
            return;
        };
        let link = Arc::clone(self);
        tokio::spawn(async move {
            // Measure the debounce from the first dirty write. Later writes
            // share this copy without pushing its deadline into the future.
            tokio::time::sleep_until((due + Duration::from_millis(350)).into()).await;
            let permit = link.queue.clone().lock_owned().await;
            tokio::task::spawn_blocking(move || {
                let _guards = (saving, permit);
                if *link.recovery_due.lock().unwrap() != Some(due) || link.path("stop").exists() {
                    return;
                }
                let result = link.status(&Value::Null, true).and_then(|scene| {
                    if scene["phase"] == "online" && scene["headless"] == true {
                        link.checkpoint(&scene, "Live edit recovery", true, None)?;
                    }
                    Ok(())
                });
                // exchange clears the dirty timestamp only after durable
                // publication, while pending still excludes newer writes.
                if let Err(error) = result {
                    tracing::warn!(%error, "Could not save Studio recovery copy");
                }
            });
        });
    }

    pub(super) fn checkpoint(
        &self,
        payload: &Value,
        name: &str,
        automatic: bool,
        restore: Option<Uuid>,
    ) -> Result<Value> {
        self.save(payload, name, automatic, restore, None)
    }

    fn save(
        &self,
        payload: &Value,
        name: &str,
        automatic: bool,
        restore: Option<Uuid>,
        rollback: Option<Rollback>,
    ) -> Result<Value> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control),
            "Choose a short checkpoint name."
        );
        let dir = root(&self.owner)?;
        let id = Uuid::new_v4();
        let base = dir.join(id.to_string());
        let field = |key: &str| {
            (!automatic)
                .then(|| {
                    payload["params"][key]
                        .as_str()
                        .or_else(|| payload[key].as_str())
                })
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let version = Version {
            id,
            name: name.into(),
            created: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
            file: payload["file"].as_str().unwrap_or_default().into(),
            scene: payload["scene"].as_str().unwrap_or_default().into(),
            frame: 0,
            bytes: 0,
            automatic,
            parent: self.parent,
            mergeable: false,
            origin: None,
            preview: None,
            change: None,
            note: field("note"),
            label: field("label"),
            library: None,
            rollback,
        };
        fs::create_dir_all(&dir)?;
        fs::create_dir(&base)?;
        let command = json!({"op":"checkpoint","ticket":payload["ticket"],"scene":payload["scene"],"file":payload["file"],
            "checkpointPath":base.join("scene.blend"),"manifest":true});
        let mut saved = self
            .exchange(command, None, Some((version, restore)))
            .inspect_err(|_| {
                // Never erase a possibly complete file if Blender timed out.
                let _ = fs::remove_dir(&base);
            })?;
        if let Some(Value::String(revision)) = saved
            .as_object_mut()
            .and_then(|v| v.remove("previewRevision"))
        {
            if let Err(error) = self.preview_checkpoint(payload, &base, &revision) {
                tracing::warn!(%error, "Checkpoint saved without thumbnail");
            }
        }
        Ok(saved)
    }

    // The inline solid preview has a mesh-size limit. Use the private
    // textured view for a manual background save that exceeded it. Never
    // attach a later edit or turn a successful save into a retryable error.
    fn preview_checkpoint(&self, payload: &Value, base: &Path, revision: &str) -> Result<()> {
        let mut view = self.command(
            json!({"op":"view","ticket":payload["ticket"],"file":payload["file"],"scene":payload["scene"],
                   "params":{"angle":"iso","resolution":288,"shading":"textured","samples":2}}),
            None,
        )?;
        self.preflight(payload)?;
        ensure!(
            self.cache
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|c| c.revision == revision),
            "Scene changed during capture."
        );
        let image = if view["png"].is_string() {
            "png"
        } else {
            "image"
        };
        let Value::String(png) = view[image].take() else {
            bail!("No checkpoint image.");
        };
        let path = base.join("version.json");
        let mut doc = read_json(&path)?;
        doc["preview"] = json!(thumbnail(png).context("Invalid thumbnail.")?);
        memory::persist(&path, doc)?;
        Ok(())
    }
}

impl Version {
    // Surface pins belong to the logical model across worker and branch changes.
    pub(super) fn source_id(&self) -> Option<&str> {
        self.origin
            .as_deref()?
            .rsplit_once('-')
            .map(|(_, source)| source)
    }

    pub(super) fn publish(mut self, link: &Link, restore: Option<Uuid>) -> Result<Value> {
        let dir = root(&link.owner)?;
        let base = dir.join(self.id.to_string());
        let scene = File::options()
            .read(true)
            .write(true)
            .open(base.join("scene.blend"))?;
        self.bytes = scene.metadata()?.len();
        ensure!(self.bytes > 0, "Blender wrote an empty checkpoint.");
        scene.sync_all()?;
        self.mergeable = base.join("merge.json").is_file();
        let current = link.status(&Value::Null, true)?;
        self.frame = current["frame"].as_i64().unwrap_or_default();
        self.origin = origin(link, &current);
        self.change = Some(change_summary(link, &current, self.frame));
        // exchange still owns pending. A previous preview can never stand in
        // for a failed capture. This also covers saves immediately before a
        // branch switch, which leave the current Blender process behind.
        let reply = read_json(&link.path("reply.json")).unwrap_or_default();
        if reply["result"]["thumbnail"] == true {
            if let Ok(Value::String(png)) = link.image("thumbnail.png") {
                self.preview = thumbnail(png);
            }
        }
        let mut manifest = tempfile::NamedTempFile::new_in(&base)?;
        serde_json::to_writer(&mut manifest, &self)?;
        manifest.flush()?;
        manifest.as_file().sync_all()?;
        manifest.persist_noclobber(base.join("version.json"))?;
        remember_active(&dir, self.id);
        // Preserve ancestors of named and active branches for future merges.
        // The restore path already owns RESTORE. A concurrent ordinary
        // save may publish, but must defer rotation to the next save.
        let rotation = if self.automatic && restore.is_none() {
            RESTORE.try_lock().ok()
        } else {
            None
        };
        if self.automatic && (restore.is_some() || rotation.is_some()) {
            if let Ok(versions) = list(&dir) {
                let parents: HashMap<_, _> = versions.iter().map(|v| (v.id, v.parent)).collect();
                let mut keep = HashSet::new();
                for mut id in versions
                    .iter()
                    .filter(|v| !v.automatic)
                    .map(|v| v.id)
                    .chain(
                        versions
                            .iter()
                            .filter(|v| v.automatic)
                            .take(RECENT)
                            .map(|v| v.id),
                    )
                    .chain(restore)
                    .chain(link.parent)
                {
                    while keep.insert(id) {
                        let Some(Some(parent)) = parents.get(&id) else {
                            break;
                        };
                        id = *parent;
                    }
                }
                for old in versions.iter().filter(|v| v.automatic).skip(RECENT) {
                    if !keep.contains(&old.id) && old.id != self.id {
                        let _ = remove_files(&dir, old.id);
                    }
                }
            }
        }
        if let Some(id) = restore {
            if let Some(rollback) = &self.rollback {
                ensure!(
                    current["phase"] == "online"
                        && current["headless"].is_boolean()
                        && link.collab.lock().unwrap().epoch() == rollback.epoch.as_str(),
                    "Studio permissions or session changed. Inspect again before restoring."
                );
                if rollback.in_place {
                    ensure!(current["headless"] == true, "Expected background Blender.");
                    return Ok(json!({"recovery":self.id, "command":reply["id"]}));
                }
            }
            let mut branch = start_branch(&link.owner, id, Some(link))?;
            branch["recovery"] = json!(self.id);
            return Ok(branch);
        }
        let fallback = !self.automatic && self.preview.is_none() && current["headless"] == true;
        self.preview = None;
        let mut saved = json!(self);
        if fallback {
            if let Some(cached) = link.cache.lock().unwrap().as_ref() {
                saved["previewRevision"] = json!(cached.revision);
            }
        }
        Ok(saved)
    }
}

#[cfg(test)]
#[test]
fn recovery_keeps_the_newest_batch_lead_and_counts_edits_separately() {
    let item = |batch: &str, size: u64, name: &str, detail: &str| {
        json!({"phase":"applied","at":10,"batch":batch,"batchSize":size,
            "name":name,"detail":detail})
    };
    let events = [
        json!({"phase":"applied","at":10,"name":"Camera","detail":"Move"}),
        item("older", 6, "Cape", "Brush"),
        item(
            "latest",
            4,
            "Face",
            "Brush · pixel (219, 171) · center (1, 2, 3)",
        ),
        item("latest", 4, "Eyes", "Brush"),
        item("latest", 4, "Lashes", "Brush"),
        item("latest", 4, "Pin lights", "Brush"),
    ];
    assert_eq!(
        activity_changes(&events, 10),
        [
            "4 edits · Face · Brush · pixel (219, 171) + Eyes, Lashes, Pin lights",
            "6 edits · Cape · Brush",
            "Move · Camera",
        ]
    );
}

#[cfg(test)]
#[tokio::test]
async fn recall_follows_the_current_decision_and_skips_an_incomplete_save() -> Result<()> {
    let _serial = super::tests::SERIAL.lock().await;
    let temp = tempfile::tempdir()?;
    *TEST_ROOT.lock().unwrap() = Some(temp.path().to_owned());
    let owner = "designer";
    let dir = root(owner)?;
    let id = Uuid::new_v4();
    for (version, created, bytes) in [(id, 1, 5), (Uuid::new_v4(), 2, 90)] {
        let base = dir.join(version.to_string());
        fs::create_dir_all(&base)?;
        fs::write(base.join("scene.blend"), b"scene")?;
        let doc = json!({"id":version,"name":"Recovery","file":"model.blend",
            "scene":"Scene","frame":2,"created":created,"bytes":bytes,"automatic":true});
        fs::write(base.join("version.json"), serde_json::to_vec(&doc)?)?;
    }
    let scope = memory::scope("project", owner);
    link_design(owner, id, &scope, false)?;
    let catalog = memory::studio_dir()?
        .join("designs")
        .join(scope)
        .join("catalog.json");
    let mut doc = json!({"items":[{"id":Uuid::new_v4(),"checkpointOwner":owner,"checkpoint":id,
        "label":"Cape","status":"approved","note":"Keep the amber rim"}]});
    memory::persist(&catalog, doc.clone())?;
    let query = json!({"query":"approved CAPE amber"});
    assert_eq!(select(owner, &dir, &query)?, id);
    let rows = versions(owner)?;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["automatic"], false);
    doc["items"][0]["status"] = json!("rejected");
    doc["items"][0]["note"] = json!("Previously approved amber rim looks too bright");
    memory::persist(&catalog, doc)?;
    assert!(select(owner, &dir, &query).is_err());
    assert_eq!(select(owner, &dir, &json!({"note":"rejected amber"}))?, id);
    *TEST_ROOT.lock().unwrap() = None;
    Ok(())
}
