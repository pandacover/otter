//! Immutable, task-local scene copies. Only the desktop chooses a version.
//! Blender writes to the final directory so its relative asset paths stay valid.
//! A checkpoint is visible only once its manifest is atomically published.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Serialize, Deserialize)]
pub(super) struct Version {
    id: Uuid,
    name: String,
    created: u64,
    file: String,
    scene: String,
    frame: i64,
    bytes: u64,
    automatic: bool,
    parent: Option<Uuid>,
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
    let version: Version = serde_json::from_value(read_json(&base.join("version.json"))?)?;
    ensure!(
        version.id == id
            && version.bytes > 0
            && fs::metadata(base.join("scene.blend"))?.len() == version.bytes,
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
                if let Ok(version) = read(dir, id) {
                    entries.push(version);
                }
            }
        }
    }
    entries.sort_unstable_by_key(|v| std::cmp::Reverse(v.created));
    Ok(entries)
}

pub(super) fn versions(owner: &str) -> Result<Value> {
    Ok(json!(list(&root(owner)?)?))
}

fn remove_files(dir: &Path, id: Uuid) -> Result<()> {
    let base = dir.join(id.to_string());
    fs::remove_file(base.join("scene.blend"))?;
    fs::remove_file(base.join("version.json"))?;
    fs::remove_dir(base)?;
    Ok(())
}

pub(super) fn delete(owner: &str, payload: &Value) -> Result<Value> {
    let dir = root(owner)?;
    let id: Uuid = serde_json::from_value(payload["version"].clone())?;
    read(&dir, id)?;
    remove_files(&dir, id)?;
    Ok(json!({"deleted":true}))
}

pub(super) fn open(owner: &str, payload: &Value, link: Option<&Link>) -> Result<Value> {
    let id: Uuid = serde_json::from_value(payload["version"].clone())?;
    let dir = root(owner)?;
    read(&dir, id)?;
    if let Some(link) = link {
        link.check(owner, payload["session"].as_str().unwrap_or_default())?;
        ensure!(
            link.preflight(payload)?["headless"] == true,
            "Save your Blender project and disconnect the desktop window first."
        );
        // The pending-command guard covers the recovery save AND link swap.
        return link.checkpoint(payload, "Before opening another version", true, Some(id));
    }
    ensure!(
        payload.get("session").is_none(),
        "Studio disconnected. Reopen the checkpoint list."
    );
    start_branch(owner, id, None)
}

fn start_branch(owner: &str, id: Uuid, previous: Option<&Link>) -> Result<Value> {
    let dir = root(owner)?;
    read(&dir, id)?;
    let source = dir.join(id.to_string()).join("scene.blend");
    start_session(owner, "background", Some(source), None, Some(id), previous)
}

impl Link {
    // Coalesce live changes on the existing lease tick, without delaying
    // heartbeats or blocking the worker that accepts new agent requests.
    pub(super) fn schedule_recovery(self: &Arc<Self>) {
        let mut due = self.recovery_due.lock().unwrap();
        if !due.is_some_and(|at| at <= Instant::now()) {
            return;
        }
        *due = Some(Instant::now() + Duration::from_secs(60));
        let link = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let result = link.status(&Value::Null, true).and_then(|scene| {
                ensure!(
                    scene["phase"] == "online" && scene["headless"] == true,
                    "Blender unavailable."
                );
                link.checkpoint(&scene, "Live edit recovery", true, None)
            });
            if let Err(error) = result {
                tracing::warn!(%error, "Could not save Studio recovery copy");
            }
        });
    }

    pub(super) fn checkpoint(
        &self,
        payload: &Value,
        name: &str,
        automatic: bool,
        restore: Option<Uuid>,
    ) -> Result<Value> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control),
            "Choose a short checkpoint name."
        );
        let dir = root(&self.owner)?;
        let id = Uuid::new_v4();
        let base = dir.join(id.to_string());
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
        };
        fs::create_dir_all(&dir)?;
        fs::create_dir(&base)?;
        let command = json!({"op":"checkpoint","ticket":payload["ticket"],"scene":payload["scene"],"file":payload["file"],
            "checkpointPath":base.join("scene.blend")});
        let result = self.exchange(command, None, Some((version, restore)));
        if result.is_err() {
            // Never erase a possibly complete file if Blender timed out.
            let _ = fs::remove_dir(&base);
        }
        result
    }
}

impl Version {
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
        self.frame = link.status(&Value::Null, true)?["frame"]
            .as_i64()
            .unwrap_or_default();
        let mut manifest = tempfile::NamedTempFile::new_in(&base)?;
        serde_json::to_writer(&mut manifest, &self)?;
        manifest.flush()?;
        manifest.as_file().sync_all()?;
        manifest.persist_noclobber(base.join("version.json"))?;
        // Keep the four newest recovery points and any active or requested base.
        // User-named versions are never rotated.
        if self.automatic {
            if let Ok(versions) = list(&dir) {
                for old in versions.iter().filter(|v| v.automatic).skip(4) {
                    if Some(old.id) != restore && Some(old.id) != link.parent && old.id != self.id {
                        let _ = remove_files(&dir, old.id);
                    }
                }
            }
        }
        if let Some(id) = restore {
            return start_branch(&link.owner, id, Some(link));
        }
        Ok(json!(self))
    }
}
