//! Keep reference video access behind an explicit desktop file picker. Only
//! derived body landmarks are shared with Blender in the current session.
use super::*;

static RUNNING: Mutex<()> = Mutex::new(());

pub(super) fn extract(link: &Link, payload: &Value) -> Result<Value> {
    let _guard = RUNNING
        .try_lock()
        .map_err(|_| anyhow!("A capture is already in progress."))?;
    link.preflight(payload)?;
    let offset = payload["offset"]
        .as_f64()
        .context("Enter a video offset.")?;
    let duration = payload["duration"]
        .as_f64()
        .context("Enter a clip length.")?;
    ensure!(
        (0.0..=86400.0).contains(&offset) && (0.4..=10.0).contains(&duration),
        "Use a clip between 0.4 and 10 seconds."
    );
    let root =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Video capture needs Windows.")?)
            .join("com.pandacover.zero")
            .join("pose-v1");
    let python = root.join("Scripts/python.exe");
    let model = root.join("pose.task");
    ensure!(python.is_file() && model.is_file(), "From the Zero source folder run py -3.13 tools/pose/setup.py once to install local pose capture.");
    let app = APP.get().context("Studio not initialized.")?;
    let window = app
        .get_webview_window("main")
        .context("Workspace closed.")?;
    let Some(file) = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Select a local reference video")
        .add_filter("Video", &["mp4", "mov", "m4v", "avi", "mkv", "webm"])
        .blocking_pick_file()
    else {
        return Ok(json!({"canceled":true}));
    };
    let path = file
        .into_path()
        .map_err(|_| anyhow!("Choose a local file."))?;
    let info = path.metadata()?;
    ensure!(
        path.is_absolute() && info.is_file() && info.len() <= (1 << 30),
        "Choose a local video up to 1 GiB."
    );
    link.preflight(payload)?;

    let script = link.path("extract.py");
    fs::write(&script, include_bytes!("../../../tools/pose/extract.py"))?;
    let part = tempfile::NamedTempFile::new_in(link.folder.path())?;
    let mut cmd = Command::new(python);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg("-I")
        .arg(script)
        .arg(path)
        .arg(model)
        .arg(offset.to_string())
        .arg(duration.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::from(part.as_file().try_clone()?))
        .stderr(Stdio::null())
        .spawn()?;
    drop(cmd);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) || link.path("stop").exists() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Video capture interrupted. Try a shorter clip.");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    ensure!(
        status.success() && part.as_file().metadata()?.len() <= 1_048_576,
        "Pose capture failed. Check the pose installation or try a smaller clip."
    );
    let mut data: Value =
        serde_json::from_slice(&fs::read(part.path())?).context("Invalid pose data.")?;
    if let Some(error) = data["error"].as_str() {
        bail!("{error}");
    }
    ensure!(
        data["poses"]
            .as_array()
            .is_some_and(|poses| (3..=151).contains(&poses.len())),
        "No pose track found."
    );
    link.preflight(payload)?;
    data["ticket"] = payload["ticket"].clone();
    fs::write(part.path(), serde_json::to_vec(&data)?)?;
    part.persist(link.path("capture.json"))?;
    Ok(json!({"canceled":false}))
}
