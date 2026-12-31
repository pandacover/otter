//! Persistent Blender worker and shared viewport for the active Studio task.
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use tempfile::TempDir;
use uuid::Uuid;

mod activity;
mod assets;
mod capture;
mod checkpoints;
mod collab;
pub(crate) mod gameplay;
mod godot;
mod media;
pub(crate) mod memory;
mod session;
pub(crate) use session::ensure_agent_session;
pub(crate) mod visuals;
use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(test)]
pub(crate) use collab::agent;
pub(crate) use collab::agent_in;
#[cfg(test)]
mod tests;

static APP: OnceLock<AppHandle> = OnceLock::new();
static ACTIVE: Mutex<Option<Arc<Link>>> = Mutex::new(None);
static QUITTING: AtomicBool = AtomicBool::new(false);

pub(crate) fn init(app: AppHandle) {
    let _ = APP.set(app);
}

pub(crate) fn active() -> bool {
    ACTIVE.lock().unwrap().is_some()
}

pub(crate) fn linked(thread: &str) -> bool {
    ACTIVE
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.admits(thread))
}

pub(crate) fn shutdown() {
    QUITTING.store(true, Ordering::Release);
    let link = ACTIVE.lock().unwrap().clone();
    if let Some(s) = link {
        if let Err(error) = s.save_pending() {
            tracing::warn!(%error, "Could not save the closing Studio scene");
        }
        ACTIVE.lock().unwrap().take();
        s.stop();
    }
}

struct Link {
    owner: String,
    parent: Option<Uuid>,
    id: String,
    folder: TempDir,
    started: Instant,
    child: Mutex<Option<Child>>,
    console: Option<Value>,
    // Only one consumer of request.json and reply.json at a time. Preserve
    // the pending ID across timeouts so nobody can overwrite a delayed command.
    pending: Mutex<Option<String>>,
    cache: Mutex<Option<Cache>>,
    collab: Mutex<collab::Collaboration>,
    feed: Mutex<activity::Feed>,
    godot: Mutex<godot::State>,
    recovery_due: Mutex<Option<Instant>>,
    queue: Arc<tokio::sync::Mutex<()>>,
}

struct Cache {
    stamp: (SystemTime, u64),
    revision: String,
    state: Value,
    previous: Option<(String, Vec<usize>)>,
}

// Keep one step of indices only. A slow/rejoining viewer receives a full
// catalog if it missed the base or object ordering changed.
fn changed_rows(previous: &Cache, state: &Value) -> Option<(String, Vec<usize>)> {
    if previous.state["ticket"] != state["ticket"]
        || previous.state["snapshot"] != state["snapshot"]
    {
        return None;
    }
    let before = previous.state["objects"].as_array()?;
    let after = state["objects"].as_array()?;
    if before.len() != after.len() {
        return None;
    }
    let mut changed = Vec::new();
    for (i, (a, b)) in before.iter().zip(after).enumerate() {
        if a["uid"] != b["uid"] {
            return None;
        }
        if a != b {
            changed.push(i);
            if changed.len() > after.len() / 2 {
                return None;
            }
        }
    }
    Some((previous.revision.clone(), changed))
}

fn blender() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("ZERO_BLENDER_EXE") {
        let path = PathBuf::from(p);
        ensure!(
            path.is_absolute() && path.is_file(),
            "Check ZERO_BLENDER_EXE."
        );
        return Ok(path);
    }
    let base = PathBuf::from(
        std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:/Program Files".into()),
    )
    .join("Blender Foundation");
    fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("blender.exe"))
        .filter(|p| p.is_file())
        .max_by_key(|p| {
            p.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse::<u32>().ok())
                .collect::<Vec<_>>()
        })
        .context("Blender not found. Set ZERO_BLENDER_EXE to blender.exe and restart Zero.")
}

fn pick(save: bool) -> Result<Option<PathBuf>> {
    let app = APP.get().context("Studio not initialized.")?;
    let window = app
        .get_webview_window("main")
        .context("Workspace closed.")?;
    let dialog = app.dialog().file().set_parent(&window);
    let file = if save {
        dialog
            .set_file_name("Studio-copy.blend")
            .add_filter("Blender project", &["blend"])
            .blocking_save_file()
    } else {
        dialog
            .set_title("Open a trusted project or model in headless Blender")
            .add_filter("Blender, GLB or VRM", &["blend", "glb", "vrm"])
            .blocking_pick_file()
    };
    file.map(|f| f.into_path().map_err(|_| anyhow!("Choose a local file.")))
        .transpose()
}

fn start(
    thread: &str,
    op: &str,
    source: Option<PathBuf>,
    upload: Option<Vec<u8>>,
) -> Result<Value> {
    start_session(thread, op, source, upload, None, None)
}

fn start_session(
    thread: &str,
    op: &str,
    source: Option<PathBuf>,
    upload: Option<Vec<u8>>,
    parent: Option<&checkpoints::Version>,
    previous: Option<&Link>,
) -> Result<Value> {
    ensure!(
        !thread.is_empty(),
        "Choose a task before connecting Blender."
    );
    ensure!(
        previous.is_some() || !active(),
        "Disconnect the current Blender session first."
    );
    let folder = tempfile::Builder::new().prefix("zero-studio-").tempdir()?;
    let file = |name: &str| folder.path().join(name);
    let script = file("bridge.py");
    fs::write(&script, include_bytes!("../../tools/blender/bridge.py"))?;
    fs::write(
        file("edits.py"),
        include_bytes!("../../tools/blender/edits.py"),
    )?;
    fs::write(
        file("modifiers.py"),
        include_bytes!("../../tools/blender/modifiers.py"),
    )?;
    fs::write(
        file("view.py"),
        include_bytes!("../../tools/blender/view.py"),
    )?;
    fs::write(
        file("merge.py"),
        include_bytes!("../../tools/blender/merge.py"),
    )?;
    fs::write(
        file("incremental.py"),
        include_bytes!("../../tools/blender/incremental.py"),
    )?;
    for (name, source) in [
        (
            "modeling.py",
            include_str!("../../tools/blender/modeling.py"),
        ),
        ("rigging.py", include_str!("../../tools/blender/rigging.py")),
        (
            "observer.py",
            include_str!("../../tools/blender/observer.py"),
        ),
        ("stream.py", include_str!("../../tools/blender/stream.py")),
        ("picking.py", include_str!("../../tools/blender/picking.py")),
        ("motion.py", include_str!("../../tools/blender/motion.py")),
        ("curves.py", include_str!("../../tools/blender/curves.py")),
        ("physics.py", include_str!("../../tools/blender/physics.py")),
        (
            "comparison.py",
            include_str!("../../tools/blender/comparison.py"),
        ),
        (
            "transfer.py",
            include_str!("../../tools/blender/transfer.py"),
        ),
        (
            "operations.py",
            include_str!("../../tools/blender/operations.py"),
        ),
        (
            "python_job.py",
            include_str!("../../tools/blender/python_job.py"),
        ),
        ("layers.py", include_str!("../../tools/blender/layers.py")),
        ("shader.py", include_str!("../../tools/blender/shader.py")),
        (
            "activity.py",
            include_str!("../../tools/blender/activity.py"),
        ),
        (
            "zero_trace.py",
            include_str!("../../tools/blender/zero_trace.py"),
        ),
        ("capture.py", include_str!("../../tools/blender/capture.py")),
        (
            "evaluation.py",
            include_str!("../../tools/blender/evaluation.py"),
        ),
    ] {
        fs::write(file(name), source)?;
    }
    fs::write(file("lease"), [])?;
    let id = Uuid::new_v4().to_string();
    let mut response = json!({"phase":"starting","session":id});
    let mut command = None;
    if op == "attach" {
        response["console"] = json!(format!(
            "import runpy; _zero = runpy.run_path({}, init_globals={{'ZERO_LINK':{}}})",
            serde_json::to_string(&script)?,
            serde_json::to_string(folder.path())?
        ));
    } else {
        let mut cmd = Command::new(blender()?);
        // A command-line thread count would override the private Cycles budget.
        cmd.args(["--background", "--factory-startup", "--disable-autoexec"]);
        if let Some(version) = parent {
            cmd.env("ZERO_STUDIO_FILE", &version.file);
            if let Some(source) = version.source_id() {
                cmd.env("ZERO_STUDIO_SOURCE", source);
            }
        }
        if let Some(bytes) = upload {
            assets::receive(&bytes, &file("asset.glb"))?;
        }
        if let Some(path) = source {
            ensure!(
                path.is_absolute() && path.is_file(),
                "Choose a local project or model."
            );
            match assets::extension(&path).as_str() {
                "blend" => {
                    cmd.arg(path);
                }
                "glb" | "vrm" => {
                    cmd.env("ZERO_SOURCE_PATH", &path);
                    assets::import(&path, &file("asset.glb"))?
                }
                _ => bail!("Choose a .blend, .glb or .vrm file."),
            }
        }
        cmd.args(["--python-exit-code", "1", "--python"])
            .arg(script)
            .env("ZERO_BLENDER_LINK", folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW hides the console, not Blender's UI.
        }
        command = Some(cmd);
    }
    let mut slot = ACTIVE.lock().unwrap();
    ensure!(!QUITTING.load(Ordering::Acquire), "Zero is closing.");
    ensure!(
        slot.as_deref().map(|s| &s.id) == previous.map(|s| &s.id),
        "Another task connected to Blender."
    );
    let child = command
        .as_mut()
        .map(Command::spawn)
        .transpose()
        .context("Could not start Blender")?;
    let link = Arc::new(Link {
        owner: thread.to_owned(),
        parent: parent.map(|version| version.id),
        id,
        folder,
        started: Instant::now(),
        child: Mutex::new(child),
        console: response.get("console").cloned(),
        pending: Mutex::new(None),
        cache: Mutex::new(None),
        collab: Mutex::default(),
        feed: Mutex::default(),
        godot: Mutex::default(),
        recovery_due: Mutex::default(),
        queue: Arc::default(),
    });
    // The bridge also checks lease expiry so an app crash won't strand a worker.
    let weak = Arc::downgrade(&link);
    tokio::spawn(async move {
        let mut last_lease = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(link) = weak.upgrade() else { break };
            if link.path("stop").exists() || QUITTING.load(Ordering::Acquire) {
                break;
            }
            if link.exited().unwrap_or(false) {
                if link.path("state.json").is_file() && APP.get().is_some() {
                    session::recover(link).await;
                }
                break;
            }
            if last_lease.elapsed() >= Duration::from_secs(15) {
                if let Err(error) = link.renew_lease().await {
                    tracing::warn!(%error, "Could not renew the Blender link");
                } else {
                    last_lease = Instant::now();
                }
            }
            link.schedule_recovery();
        }
    });
    if let Some(previous) = previous {
        previous.stop();
    }
    *slot = Some(link);
    Ok(response)
}

impl Link {
    async fn renew_lease(&self) -> std::io::Result<()> {
        // Blender checks mtime. Truncating an already empty file on Windows
        // can leave its timestamp unchanged, expiring a healthy link after 90s.
        tokio::fs::write(self.path("lease"), b"1").await
    }

    fn path(&self, file: &str) -> PathBuf {
        self.folder.path().join(file)
    }

    fn save_pending(&self) -> Result<()> {
        if self.exited()? || self.recovery_due.lock().unwrap().is_none() {
            return Ok(());
        }
        let state = self.status(&Value::Null, true)?;
        if state["phase"] == "online" && state["headless"] == true {
            self.checkpoint(&state, "Before closing", true, None)?;
        }
        Ok(())
    }

    fn stop(&self) {
        // Interactive windows belong to the user, so never terminate the child.
        let _ = fs::write(self.path("stop"), []);
    }

    fn exited(&self) -> Result<bool> {
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            return Ok(child.try_wait()?.is_some());
        }
        Ok(false)
    }

    fn check(&self, thread: &str, session: &str) -> Result<()> {
        ensure!(
            thread == self.owner && session == self.id,
            "Blender session changed. Refresh Studio."
        );
        Ok(())
    }

    fn status(&self, known: &Value, header_only: bool) -> Result<Value> {
        let busy = self.pending.try_lock().is_err();
        let stale = fs::metadata(self.path("alive"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .unwrap_or_else(|| self.started.elapsed());
        let lost = if self.exited()? {
            Some("Blender closed or failed to load the project. Disconnect to retry.")
        } else if !busy
            && stale > Duration::from_secs(45)
            && (self.console.is_none() || self.path("claim").exists())
        {
            Some("Waiting for Blender. Check the window or reconnect.")
        } else {
            None
        };
        if let Some(error) = lost {
            return Ok(json!({"phase":"lost","session":self.id,"error":error}));
        }
        // Blender publishes by atomic replacement. Most polls only stat the file.
        let mut cache = self.cache.lock().unwrap();
        let path = self.path("state.json");
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(json!({"phase":"starting","session":self.id,"console":self.console}));
            }
            Err(e) => return Err(e.into()),
        };
        let stamp = (meta.modified()?, meta.len());
        if cache.as_ref().is_none_or(|entry| entry.stamp != stamp) {
            let state = read_json(&path)?;
            ensure!(state.is_object(), "Invalid Blender state.");
            *cache = Some(Cache {
                stamp,
                previous: cache.as_ref().and_then(|old| changed_rows(old, &state)),
                revision: Uuid::new_v4().to_string(),
                state,
            });
        }
        let entry = cache.as_ref().unwrap();
        let mut policy = self.collab.lock().unwrap();
        policy.scene(&entry.state["ticket"], self)?;
        if header_only {
            // Preflight checks should never clone a scene's entire object catalog.
            let state = &entry.state;
            return Ok(json!({
                "phase":"online", "busy":busy, "file":state["file"], "scene":state["scene"],
                "ticket":state["ticket"], "source":state["source"], "fps":state["fps"], "start":state["start"], "frame":state["frame"], "snapshot":state["snapshot"], "headless":state["headless"]
            }));
        }
        let revision = format!("{}-{}", entry.revision, policy.revision);
        if known.as_str() == Some(revision.as_str()) {
            return Ok(json!({"phase":"unchanged","revision":revision,"busy":busy}));
        }
        let collab = policy.describe();
        drop(policy);
        if let Some((base, _)) = known.as_str().and_then(|s| s.rsplit_once('-')) {
            let mut patch = json!({"phase":"patch","base":known,"revision":revision,"busy":busy,"collab":collab});
            if base == entry.revision {
                return Ok(patch);
            }
            if let Some((_, indices)) = entry.previous.as_ref().filter(|(id, _)| id == base) {
                let rows: Vec<_> = indices
                    .iter()
                    .map(|&i| (i, &entry.state["objects"][i]))
                    .collect();
                let fields: serde_json::Map<_, _> = entry
                    .state
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(k, _)| k.as_str() != "objects")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                patch["fields"] = Value::Object(fields);
                patch["rows"] = json!(rows);
                return Ok(patch);
            }
        }
        let mut result = entry.state.clone();
        result["owner"] = json!(self.owner);
        result["parentVersion"] = json!(self.parent);
        result["collab"] = collab;
        result["session"] = json!(self.id);
        result["revision"] = json!(revision);
        result["busy"] = json!(busy);
        result["phase"] = json!("online");
        Ok(result)
    }

    fn reply(&self, id: &str) -> Result<Option<Value>> {
        let path = self.path("reply.json");
        if !path.exists() {
            return Ok(None);
        }
        let value = read_json(&path)?;
        Ok((value["id"] == id).then_some(value))
    }

    fn preflight(&self, command: &Value) -> Result<Value> {
        let current = self.status(&Value::Null, true)?;
        ensure!(current["phase"] == "online", "Blender is not ready.");
        for key in ["ticket", "scene", "file"] {
            ensure!(
                command[key] == current[key],
                "Scene changed. Refresh Blender."
            );
        }
        Ok(current)
    }

    fn command(&self, command: Value, agent: Option<&str>) -> Result<Value> {
        self.exchange(command, agent, None)
    }

    fn exchange(
        &self,
        mut command: Value,
        agent: Option<&str>,
        checkpoint: Option<(checkpoints::Version, Option<Uuid>)>,
    ) -> Result<Value> {
        let op = command["op"].as_str().unwrap_or_default().to_owned();
        ensure!(
            matches!(
                op.as_str(),
                "sync"
                    | "select"
                    | "color"
                    | "frame"
                    | "copy"
                    | "edit"
                    | "details"
                    | "undoEdit"
                    | "study"
                    | "create"
                    | "mergePlan"
                    | "mergeVersion"
                    | "view"
                    | "stream"
                    | "reference"
                    | "motion"
                    | "diagnose"
            ) || (op == "checkpoint" && checkpoint.is_some())
                || (agent.is_some()
                    && matches!(op.as_str(), "lock" | "batch" | "python" | "rollback")),
            "Unsupported Blender action."
        );
        // A desktop sync or recovery save can hold the bridge outside the
        // agent queue. Wait before preflight, never retry a submitted command.
        let inspection = matches!(
            op.as_str(),
            "study" | "details" | "view" | "stream" | "motion" | "diagnose" | "reference"
        ) || (op == "lock" && command["params"]["action"] == "list");
        let mut pending = if agent.is_some() && inspection {
            self.pending
                .lock()
                .map_err(|_| anyhow!("Blender session interrupted."))?
        } else {
            self.pending
                .try_lock()
                .map_err(|_| anyhow!("Blender is busy."))?
        };
        if let Some(id) = pending.as_ref() {
            ensure!(
                self.reply(id)?.is_some(),
                "Blender has not acknowledged the last request. Check it before reconnecting."
            );
        }
        let current = self.preflight(&command)?;
        let activity = agent
            .map(|actor| self.authorize(actor, &mut command))
            .transpose()?;
        command["actor"] = json!(agent.unwrap_or("You"));
        if agent.is_none() {
            command.as_object_mut().unwrap().remove("epoch");
        }
        let destination = if op == "copy" {
            ensure!(current["headless"] == true, "Use Save As in Blender.");
            let path = if let Some(destination) = command.get_mut("destination").map(Value::take) {
                serde_json::from_value(destination)?
            } else if let Some(path) = pick(true)? {
                path
            } else {
                return Ok(json!({"canceled":true}));
            };
            ensure!(
                assets::extension(&path) == "blend" && !path.exists(),
                "Choose a new .blend file."
            );
            Some(path)
        } else {
            None
        };
        ensure!(
            linked(&self.owner) && !self.path("stop").exists(),
            "Blender disconnected."
        );
        let id = Uuid::new_v4().to_string();
        command["id"] = json!(id);
        command["until"] = json!(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + 16);
        let bytes = serde_json::to_vec(&command)?;
        ensure!(bytes.len() <= 1024 * 1024, "Blender command too large.");
        let temp = self.path("request.part");
        fs::write(&temp, bytes)?;
        fs::rename(temp, self.path("request.json"))?;
        *pending = Some(id.clone());
        let start = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(65));
            if let Some(reply) = self.reply(&id)? {
                *pending = None;
                if let Some(message) = reply["error"].as_str().filter(|s| !s.is_empty()) {
                    bail!("{message}");
                }
                if let Some(path) = destination {
                    assets::save(&self.path("copy.blend"), &path)?;
                    return Ok(json!({"saved":true,"path":path}));
                }
                if agent.is_some()
                    && (collab::writes(&op)
                        || matches!(
                            op.as_str(),
                            "select" | "frame" | "color" | "view" | "stream"
                        ))
                {
                    session::changed(self);
                }
                if agent.is_some()
                    && (collab::writes(&op) || op == "color")
                    && current["headless"] == true
                    && reply["result"]["published"] != false
                {
                    self.recovery_due
                        .lock()
                        .unwrap()
                        .get_or_insert_with(Instant::now);
                }
                drop(activity);
                if let Some((version, restore)) = checkpoint {
                    let saved = version.publish(self, restore)?;
                    *self.recovery_due.lock().unwrap() = None;
                    return Ok(saved);
                }
                if matches!(
                    op.as_str(),
                    "details"
                        | "view"
                        | "diagnose"
                        | "mergePlan"
                        | "study"
                        | "motion"
                        | "stream"
                        | "reference"
                        | "lock"
                ) {
                    let mut result = reply["result"].clone();
                    ensure!(result.is_object(), "Blender returned no inspection data.");
                    if op == "view" || op == "reference" || result["image"] == true {
                        result["image"] = self.image("view.png")?;
                        if op == "reference" {
                            result["png"] = result["image"].take();
                        }
                    }
                    return Ok(result);
                }
                let applied = agent.is_some() && collab::writes(&op);
                let mut result = match self.status(&Value::Null, false) {
                    Ok(scene) => scene,
                    Err(error) if applied => json!({"inspectionError":error.to_string()}),
                    Err(error) => return Err(error),
                };
                result["busy"] = json!(false);
                if applied {
                    let mut feedback = reply["result"].clone();
                    // Never turn a successful mutation into a retryable error if
                    // its preview failed, or reuse images from an earlier edit.
                    for (key, path) in [("before", "before.png"), ("after", "after.png")] {
                        if feedback[key] == true {
                            match self.image(path) {
                                Ok(png) => feedback[key] = png,
                                Err(e) => {
                                    feedback[key] = Value::Null;
                                    feedback["previewError"] = json!(e.to_string());
                                }
                            }
                        }
                    }
                    result["feedback"] = feedback;
                }
                return Ok(result);
            }
            ensure!(
                start.elapsed() < Duration::from_secs(300)
                    && !self.exited()?
                    && !self.path("stop").exists(),
                "No Blender reply. Check the scene before repeating this action."
            );
        }
    }

    fn image(&self, name: &str) -> Result<Value> {
        const MAX: u64 = 22 * 1024 * 1024;
        let mut bytes = Vec::new();
        File::open(self.path(name))?
            .take(MAX + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX && bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "Invalid Blender PNG or image larger than 22 MiB. Reduce resolution."
        );
        Ok(json!(STANDARD.encode(bytes)))
    }

    fn preview(&self, snapshot: &str) -> Result<Vec<u8>> {
        // The worker atomically replaces the GLB during Python and batch edits.
        // Do not block intermediate frames on the command's final reply.
        ensure!(
            !snapshot.is_empty() && self.status(&Value::Null, true)?["snapshot"] == snapshot,
            "The preview changed. Refresh the Blender scene."
        );
        let bytes = assets::preview(self.path("preview.glb"))?;
        ensure!(
            self.status(&Value::Null, true)?["snapshot"] == snapshot,
            "The preview changed. Refresh the Blender scene."
        );
        Ok(bytes)
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    ensure!(
        size <= 16 * 1024 * 1024,
        "Blender scene metadata exceeds 16 MiB."
    );
    let mut bytes = Vec::with_capacity(size as usize);
    file.read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn dispatch(thread: &str, payload: Value) -> Result<Value> {
    ensure!(
        !thread.is_empty(),
        "Choose a task before connecting Blender."
    );
    let op = payload["op"].as_str().context("Missing Blender action.")?;
    if op == "attach" {
        return start(thread, op, None, None);
    }
    if matches!(op, "background" | "open") {
        let source = if op == "open" {
            let Some(path) = pick(false)? else {
                return Ok(json!({"canceled":true}));
            };
            Some(path)
        } else {
            None
        };
        return session::begin(thread, op, None, source);
    }
    let link = ACTIVE.lock().unwrap().clone();
    match op {
        "versions" => return checkpoints::versions(thread),
        "openVersion" => return checkpoints::open(thread, &payload, link.as_deref()),
        "deleteVersion" => {
            ensure!(
                !link.as_ref().is_some_and(|s| s.owner == thread
                    && s.parent.is_some()
                    && payload["version"] == json!(s.parent)),
                "Disconnect before removing the base of this branch."
            );
            return checkpoints::delete(thread, &payload);
        }
        _ => {}
    }
    let Some(link) = link else {
        ensure!(
            matches!(op, "status" | "disconnect"),
            "No connected Blender session."
        );
        return Ok(json!({"phase":"offline"}));
    };
    if matches!(op, "canvasActivity" | "scriptTrace") {
        return link.canvas_activity(thread, &payload);
    }
    if op == "status" {
        if thread == link.owner {
            return link.status(&payload["revision"], false);
        }
        if link.admits(thread) {
            let mut status = link.status(&payload["revision"], false)?;
            // Reading status may itself discover a new file and revoke guests.
            if link.admits(thread)
                && matches!(
                    status["phase"].as_str(),
                    Some("online" | "unchanged" | "patch")
                )
            {
                status["guest"] = json!(true);
                return Ok(status);
            }
        }
        return Ok(json!({"phase":"occupied","threadId":link.owner}));
    }
    if op == "disconnect" {
        link.check(thread, payload["session"].as_str().unwrap_or(&link.id))?;
        link.save_pending()?;
        let _guard = link
            .pending
            .try_lock()
            .map_err(|_| anyhow!("Wait for Blender to finish."))?;
        let mut slot = ACTIVE.lock().unwrap();
        if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &link)) {
            link.stop();
            *slot = None;
        }
        return Ok(json!({"phase":"offline"}));
    }
    link.check(thread, payload["session"].as_str().unwrap_or_default())?;
    if op == "godot" {
        return godot::dispatch(&link, &payload);
    }
    if op == "visualVersion" {
        return visuals::checkpoint(&link, &payload, thread);
    }
    if op == "captureVideo" {
        return capture::extract(&link, &payload);
    }
    if op == "copy" {
        let mut command = payload;
        command.as_object_mut().unwrap().remove("destination");
        return link.command(command, None);
    }
    if op == "create" {
        // Structural edits cannot be reversed by restoring a single channel.
        // Save the whole scene first. Blender checks the exact target again
        // after the recovery copy, including the tool's own version token.
        ensure!(
            serde_json::to_vec(&payload)?.len() <= 512 * 1024,
            "Studio edit too large."
        );
        link.checkpoint(&payload, "Before creation edit", true, None)?;
    }
    if matches!(op, "mergePlan" | "mergeVersion") {
        return link.merge_version(&payload);
    }
    if op == "checkpoint" {
        return link.checkpoint(
            &payload,
            payload["name"].as_str().unwrap_or_default(),
            false,
            None,
        );
    }
    if op == "collab" {
        return link.configure(payload);
    }
    link.command(payload, None)
}

pub(crate) async fn call(thread: &str, payload: Value) -> Result<Value, String> {
    let thread = thread.to_owned();
    tokio::task::spawn_blocking(move || dispatch(&thread, payload))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

pub(crate) async fn preview(
    thread: &str,
    session: &str,
    snapshot: &str,
) -> Result<Vec<u8>, String> {
    let link = ACTIVE
        .lock()
        .unwrap()
        .clone()
        .ok_or("Blender disconnected.")?;
    if session != link.id || !link.admits(thread) {
        return Err("Blender access changed.".into());
    }
    let snapshot = snapshot.to_owned();
    let thread = thread.to_owned();
    tokio::task::spawn_blocking(move || {
        let data = link.preview(&snapshot)?;
        ensure!(link.admits(&thread), "Studio access ended.");
        Ok::<_, anyhow::Error>(data)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}
