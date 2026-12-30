//! Noninteractive local media operations. Isolate captures by the authenticated task.
use super::*;
use sha2::{Digest, Sha256};

pub(super) fn agent(link: &Link, payload: &Value, path: &Path) -> Result<Value> {
    let state = link.preflight(payload)?;
    let actor = payload["actor"].as_str().context("Missing actor.")?;
    let options = &payload["params"];
    let extract = match options["action"].as_str().unwrap_or("compare") {
        "extract" => true,
        "compare" => false,
        _ => bail!("Choose extract or compare."),
    };
    let offset = options["offset"].as_f64().unwrap_or(0.);
    let duration = options["duration"].as_f64().unwrap_or(5.);
    let speed = options["speed"].as_f64().unwrap_or(1.);
    let fps = state["fps"].as_f64().unwrap_or(24.);
    let frame = payload["frame"]
        .as_i64()
        .or_else(|| options["frame"].as_i64())
        .unwrap_or_else(|| state["frame"].as_i64().unwrap_or(1));
    let start = options["start"]
        .as_i64()
        .or_else(|| state["start"].as_i64())
        .unwrap_or(1);
    let seconds = options["seconds"]
        .as_f64()
        .unwrap_or(offset + (frame as f64 - start as f64) * speed / fps);
    ensure!(
        if extract {
            (0.4..=10.).contains(&duration) && (0.0..=86400.).contains(&offset)
        } else {
            (0.0..=86400.).contains(&seconds)
        },
        "Use a valid reference time or a 0.4–10 second capture."
    );
    let root =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local media requires Windows.")?)
            .join("com.pandacover.zero/pose-v1");
    let python = root.join("Scripts/python.exe");
    let model = root.join("pose.task");
    ensure!(
        python.is_file() && (!extract || model.is_file()),
        "Run py -3.13 tools/pose/setup.py once to install local video support."
    );
    let folder = link.path(&format!("media-{:x}", Sha256::digest(actor.as_bytes())));
    fs::create_dir_all(&folder)?;
    let temp = tempfile::tempdir_in(&folder)?;
    let script = temp.path().join("decode.py");
    let mut cmd = Command::new(python);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.arg("-I").arg(&script).arg(path);
    if extract {
        fs::write(&script, include_bytes!("../../../tools/pose/extract.py"))?;
        cmd.arg(model)
            .arg(offset.to_string())
            .arg(duration.to_string());
    } else {
        fs::write(
            &script,
            include_bytes!("../../../tools/pose/reference_frame.py"),
        )?;
        cmd.arg(seconds.to_string())
            .arg(temp.path().join("pixels.npy"));
    }
    let output = temp.path().join("result.json");
    let mut child = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(File::create(&output)?)
        .spawn()?;
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if began.elapsed() > Duration::from_secs(90) || link.path("stop").exists() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Reference decoding interrupted.");
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    ensure!(
        status.success() && fs::metadata(&output)?.len() <= 1_048_576,
        "Local media worker failed."
    );
    let mut data: Value = serde_json::from_slice(&fs::read(output)?)?;
    if let Some(error) = data["error"].as_str() {
        bail!("{error}");
    }
    link.preflight(payload)?;
    let source = format!("{:x}", Sha256::digest(path.to_string_lossy().as_bytes()));
    if extract {
        let count = data["poses"]
            .as_array()
            .context("Missing pose track.")?
            .len();
        ensure!(count >= 3, "No reliable poses.");
        data["ticket"] = payload["ticket"].clone();
        data["source"] = json!(source);
        data["offset"] = json!(offset);
        let file = tempfile::NamedTempFile::new_in(&folder)?;
        fs::write(file.path(), serde_json::to_vec(&data)?)?;
        file.persist(folder.join("capture.json"))?;
        return Ok(
            json!({"count":count,"sampled":data["sampled"],"offset":offset,"duration":duration,
            "next":"Study capture on your armature for automatic mapping, or compare the same source with a rig for depth error."}),
        );
    }
    let mut command = payload.clone();
    command["frame"] = json!(frame);
    command["media"] = json!({"source":source,"time":data["time"],"dimensions":data["dimensions"],
        "directory":temp.path().file_name().context("Missing reference file.")?.to_string_lossy()});
    link.command(command, Some(actor))
}
