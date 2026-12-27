//! User-initiated Godot previews. Never run the selected project's scripts.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;

const SCENE: &[u8] = include_bytes!("../../../tools/godot/Studio.tscn");
const LIVE: &[u8] = include_bytes!("../../../tools/godot/live.gd");
const CHECK: &[u8] = include_bytes!("../../../tools/godot/validate.gd");

#[derive(Default)]
pub(super) struct State(Option<Binding>);

struct Binding {
    ticket: Value,
    folder: PathBuf,
    relay: PathBuf,
    report: Value,
    id: String,
    hash: String,
}

fn executable() -> Result<PathBuf> {
    for name in ["ZERO_GODOT_EXE", "GODOT_EXE"] {
        if let Some(path) = std::env::var_os(name).map(PathBuf::from) {
            ensure!(path.is_absolute() && path.is_file(), "Check {name}.");
            return Ok(path);
        }
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let programs = PathBuf::from(local).join("Programs");
        let found = fs::read_dir(programs)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("Godot-4"))
            .flat_map(|e| fs::read_dir(e.path()).into_iter().flatten().flatten())
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with("Godot_v4.")
                    && name.ends_with(".exe")
                    && !name.ends_with("_console.exe")
            })
            .map(|e| e.path())
            .max();
        if let Some(path) = found {
            return Ok(path);
        }
    }
    bail!("Set ZERO_GODOT_EXE to the full path of your Godot 4 executable.")
}

fn validate(engine: &Path, bytes: &[u8]) -> Result<Value> {
    let sandbox = TempDir::new()?;
    let dir = sandbox.path();
    for (name, data) in [
        ("project.godot", b"config_version=5\n".as_slice()),
        ("Studio.tscn", SCENE),
        ("live.gd", LIVE),
        ("validate.gd", CHECK),
        ("model.glb", bytes),
    ] {
        fs::write(dir.join(name), data)?;
    }
    let mut command = Command::new(engine);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut process = command
        .current_dir(dir)
        .args([
            "--headless",
            "--path",
            ".",
            "--script",
            "res://validate.gd",
            "--log-file",
            "check.log",
            "--quit-after",
            "3",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start Godot.")?;
    let started = Instant::now();
    loop {
        if let Some(status) = process.try_wait()? {
            ensure!(status.success(), "Headless Godot exited with {status}.");
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = process.kill();
            let _ = process.wait();
            bail!("Godot timed out after 60 seconds.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let report = read_json(&dir.join("result.json"))
        .context("Godot did not return results. Use Godot 4.3 or newer.")?;
    if let Some(error) = report["error"].as_str() {
        bail!("{error}");
    }
    for clip in report["clips"]
        .as_array()
        .context("Invalid Godot validation report.")?
    {
        ensure!(
            clip["missing"] == 0 && clip["tracks"] != 0,
            "Godot import has missing animation tracks in {}.",
            clip["name"]
        );
    }
    Ok(report)
}

fn plain(path: &Path, directory: bool) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Refusing to write through a reparse point."
        );
    }
    ensure!(
        if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "Expected a regular local file or directory."
    );
    Ok(())
}

fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(data)?;
    tmp.persist(path)?;
    Ok(())
}

fn pick_project() -> Result<Option<PathBuf>> {
    let app = APP.get().context("Studio not initialized.")?;
    let window = app
        .get_webview_window("main")
        .context("Workspace closed.")?;
    let Some(file) = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Choose project.godot to add a Zero Studio preview folder")
        .add_filter("Godot project", &["godot"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let path = file
        .into_path()
        .map_err(|_| anyhow!("Choose a local Godot project."))?;
    ensure!(
        path.file_name().is_some_and(|n| n == "project.godot"),
        "Choose project.godot."
    );
    plain(&path, false)?;
    let dir = path
        .parent()
        .context("Missing project folder.")?
        .canonicalize()?;
    plain(&dir.join(".godot"), true).context("Open the project in Godot once before linking.")?;
    Ok(Some(dir))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Binding {
    fn create(project: &Path, payload: &Value, report: Value, bytes: &[u8]) -> Result<Self> {
        // A fresh directory prevents an existing project asset from becoming a write target.
        let temp = tempfile::Builder::new()
            .prefix("ZeroStudio_")
            .tempdir_in(project)?;
        fs::write(temp.path().join("Studio.tscn"), SCENE)?;
        fs::write(temp.path().join("live.gd"), LIVE)?;
        fs::write(temp.path().join("model.glb"), bytes)?;
        let relay = project
            .join(".godot")
            .join(temp.path().file_name().unwrap());
        let mut binding = Self {
            ticket: payload["ticket"].clone(),
            folder: temp.path().into(),
            relay,
            report,
            id: String::new(),
            hash: digest(bytes),
        };
        binding.control(None)?;
        let _ = temp.keep();
        Ok(binding)
    }

    fn check_relay(&self) -> Result<()> {
        plain(self.relay.parent().unwrap(), true)?;
        if !self.id.is_empty() {
            let control = self.relay.with_extension("control");
            plain(&control, false)?;
            ensure!(
                read_json(&control)?["id"] == self.id,
                "Godot relay changed. Link again."
            );
        }
        Ok(())
    }

    fn control(&mut self, request: Option<&Value>) -> Result<()> {
        self.check_relay()?;
        let clips = self.report["clips"].as_array().unwrap();
        let mut clip = clips.first().unwrap_or(&Value::Null);
        let mut time = 0.;
        let mut playing = false;
        if let Some(request) = request {
            clip = clips
                .iter()
                .find(|c| c["name"] == request["clip"])
                .context("Unknown animation.")?;
            time = request["time"]
                .as_f64()
                .context("Invalid animation position.")?
                .clamp(0., clip["seconds"].as_f64().unwrap_or(0.));
            playing = request["playing"] == true;
        }
        let id = Uuid::new_v4().to_string();
        let message = serde_json::to_vec(&json!({"generation":self.report["snapshot"],"id":id,
            "clip":clip["name"],"time":time,"playing":playing}))?;
        ensure!(message.len() <= 4096, "Godot command is too long.");
        let path = self.relay.with_extension("control");
        if self.id.is_empty() {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            tmp.write_all(&message)?;
            tmp.persist_noclobber(path)?;
        } else {
            replace(&path, &message)?;
        }
        self.id = id;
        Ok(())
    }

    fn update(&mut self, report: Value, bytes: &[u8]) -> Result<()> {
        self.check_relay()?;
        plain(&self.folder, true)?;
        let model = self.folder.join("model.glb");
        plain(&model, false)?;
        let mut hash = Sha256::new();
        std::io::copy(
            &mut File::open(&model)?.take(256 * 1024 * 1024 + 1),
            &mut hash,
        )?;
        ensure!(
            format!("{:x}", hash.finalize()) == self.hash,
            "Model changed outside Zero. Link a new folder to preserve it."
        );
        replace(&model, bytes)?;
        self.hash = digest(bytes);
        self.report = report;
        self.control(None)
    }

    fn feedback(&self) -> Option<Value> {
        let path = self.relay.with_extension("feedback");
        plain(&path, false).ok()?;
        let meta = fs::metadata(&path).ok()?;
        if meta.len() > 4096 || meta.modified().ok()?.elapsed().ok()? > Duration::from_secs(2) {
            return None;
        }
        let data = read_json(&path).ok()?;
        if data["generation"] != self.report["snapshot"] || data["id"] != self.id {
            return None;
        }
        Some(json!({
            "time": data["time"].as_f64()?, "playing": data["playing"].as_bool()?,
            "clip": data["clip"].as_str()?, "issue": data["issue"].as_str()?
        }))
    }

    fn status(&self) -> Value {
        let folder = self.folder.file_name().unwrap().to_string_lossy();
        json!({"path":format!("res://{folder}/Studio.tscn"), "report":self.report,"feedback":self.feedback()})
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        if !self.id.is_empty() && self.check_relay().is_ok() {
            let _ = fs::remove_file(self.relay.with_extension("control"));
        }
    }
}

fn has_edits(scene: &Value) -> bool {
    scene["deltas"]
        .as_array()
        .is_some_and(|edits| !edits.is_empty())
}

pub(super) fn dispatch(link: &Link, payload: &Value) -> Result<Value> {
    let action = payload["action"]
        .as_str()
        .context("Missing Godot operation.")?;
    let mut slot = link
        .godot
        .try_lock()
        .map_err(|_| anyhow!("Godot is busy."))?;
    let state = &mut slot.0;
    link.preflight(payload)?;
    if state
        .as_ref()
        .is_some_and(|s| s.ticket != payload["ticket"])
        || action == "unlink"
    {
        *state = None;
    }
    match action {
        "status" | "unlink" => return Ok(state.as_ref().map_or(Value::Null, Binding::status)),
        "control" => {
            let bound = state.as_mut().context("Link a Godot project.")?;
            ensure!(
                bound.report["snapshot"] == payload["snapshot"],
                "Preview changed. Refresh Godot."
            );
            bound.control(Some(payload))?;
            return Ok(bound.status());
        }
        "validate" | "connect" | "publish" => {}
        _ => bail!("Unknown Godot action."),
    }
    ensure!(
        (action == "publish") == state.is_some(),
        "Check the current Godot link."
    );
    let engine = executable()?;
    let project = if action == "connect" {
        let Some(path) = pick_project()? else {
            return Ok(Value::Null);
        };
        Some(path)
    } else {
        None
    };

    // The viewport applies incremental transforms on top of the last GLB.
    // Bake them before handing off to another engine.
    link.preflight(payload)?;
    let mut scene = link.status(&Value::Null, false)?;
    if scene["snapshot"] == "" || has_edits(&scene) {
        scene = link.command(json!({"op":"sync","ticket":payload["ticket"],"file":payload["file"],"scene":payload["scene"]}),None)?;
    }
    let snapshot = scene["snapshot"]
        .as_str()
        .context("Refresh the Blender preview.")?;
    let bytes = link.preview(snapshot)?;
    let mut report = validate(&engine, &bytes)?;
    ensure!(
        scene["playback"].is_null() || report["clips"].as_array().is_some_and(|v| !v.is_empty()),
        "No animation was imported from the Blender timeline."
    );
    report["snapshot"] = json!(snapshot);

    let _guard = link
        .pending
        .try_lock()
        .map_err(|_| anyhow!("Blender is busy. Retry the preview."))?;
    let current = link.preflight(payload)?;
    ensure!(
        linked(&link.owner)
            && !link.path("stop").exists()
            && current["snapshot"] == snapshot
            && !has_edits(&link.status(&Value::Null, false)?),
        "Scene changed while Godot was validating. Retry the preview."
    );
    if let Some(project) = project {
        *state = Some(Binding::create(&project, payload, report, &bytes)?);
    } else if let Some(bound) = state {
        bound.update(report, &bytes)?;
    } else {
        return Ok(json!({"report":report}));
    }
    Ok(state.as_ref().unwrap().status())
}

#[test]
fn publishing_preserves_external_changes_and_ignores_old_playback() -> Result<()> {
    let project = TempDir::new()?;
    fs::create_dir(project.path().join(".godot"))?;
    let report = json!({"clips":[],"snapshot":"first"});
    let mut binding = Binding::create(
        project.path(),
        &json!({"ticket":"one"}),
        report.clone(),
        b"old",
    )?;
    let feedback = binding.relay.with_extension("feedback");
    fs::write(&feedback,json!({"generation":"first","id":binding.id,"issue":"","clip":"","time":0.0,"playing":false}).to_string())?;
    assert!(binding.feedback().is_some());
    binding.update(json!({"clips":[],"snapshot":"second"}), b"next")?;
    assert!(binding.feedback().is_none());
    let model = binding.folder.join("model.glb");
    fs::write(&model, b"edited by hand")?;
    assert!(binding.update(report, b"new").is_err());
    assert_eq!(fs::read(model)?, b"edited by hand");
    Ok(())
}
