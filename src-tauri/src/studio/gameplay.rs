//! Run a trusted workspace game in a disposable process and collect the frame plus scene data.
use super::*;

pub(super) fn agent(link: &Link, payload: &Value, root: &Path, full: bool) -> Result<Value> {
    let params = &payload["params"];
    let action = params["action"].as_str().unwrap_or("status");
    link.preflight(payload)?;
    if matches!(action, "status" | "control") {
        let mut request = payload.clone();
        request["action"] = json!(action);
        if action == "control" {
            ensure!(full, "Game controls require full access.");
            for key in ["clip", "time", "playing"] {
                request[key] = params[key].clone();
            }
        }
        let state = godot::dispatch(link, &request)?;
        return Ok(json!({"linked":!state.is_null(),"state":state}));
    }
    ensure!(full, "Running project scripts requires a full-access task.");
    ensure!(
        matches!(action, "inspect" | "preview"),
        "Use status, control, inspect or preview."
    );
    run_project(root, params)
}

pub(crate) fn run_project(root: &Path, params: &Value) -> Result<Value> {
    let action = params["action"]
        .as_str()
        .context("Specify a game operation.")?;
    ensure!(
        matches!(action, "inspect" | "preview"),
        "Choose a game inspection or preview."
    );
    let root = root.canonicalize()?;
    let project = root
        .join(params["project"].as_str().unwrap_or("."))
        .canonicalize()?;
    ensure!(
        project.starts_with(&root) && project.join("project.godot").is_file(),
        "Choose a Godot project folder in this task."
    );
    if let Some(scene) = params["scene"].as_str() {
        ensure!(
            scene.starts_with("res://") && !scene.contains(".."),
            "Use a res:// scene path."
        );
    }
    let sandbox = TempDir::new()?;
    fs::write(
        sandbox.path().join("request.json"),
        serde_json::to_vec(params)?,
    )?;
    fs::write(
        sandbox.path().join("gameplay.gd"),
        include_bytes!("../../../tools/godot/gameplay.gd"),
    )?;
    let engine = executable()?;
    let w = params["width"].as_u64().unwrap_or(960).clamp(128, 2048);
    let h = params["height"].as_u64().unwrap_or(540).clamp(128, 2048);
    let resolution = format!("{w}x{h}");
    let project = project.to_string_lossy();
    let project = project.strip_prefix(r"\\?\").unwrap_or(&project);
    let dir = sandbox
        .path()
        .to_str()
        .context("Temporary directory requires UTF-8.")?;
    let script = sandbox.path().join("gameplay.gd");
    let args = [
        "--path",
        project,
        "--fixed-fps",
        "60",
        "--audio-driver",
        "Dummy",
        "--resolution",
        &resolution,
        "--windowed",
        "--script",
        script.to_str().unwrap(),
        "--",
        dir,
    ];
    if action == "preview" {
        #[cfg(windows)]
        render_hidden(&engine, &args)?;
        #[cfg(not(windows))]
        bail!("Hidden rendering currently requires Windows. Use inspect to run headless.");
    } else {
        let mut command = Command::new(engine);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .arg("--headless")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() > Duration::from_secs(60) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Godot inspection timed out.");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let mut result = read_json(&sandbox.path().join("report.json")).context(
        "Game exited without an inspection report. Check project imports and startup scripts.",
    )?;
    if let Some(error) = result["error"].as_str() {
        bail!("{error}");
    }
    if action == "preview" {
        let png = fs::read(sandbox.path().join("frame.png"))?;
        ensure!(
            png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() <= 22 * 1024 * 1024,
            "Invalid Godot frame."
        );
        result["png"] = json!(STANDARD.encode(png));
    }
    Ok(result)
}

fn executable() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("ZERO_GODOT_EXE").or_else(|| std::env::var_os("GODOT_EXE"))
    {
        let path = PathBuf::from(path);
        ensure!(
            path.is_absolute() && path.is_file(),
            "Check the configured Godot path."
        );
        return Ok(path);
    }
    let programs =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Programs");
    fs::read_dir(programs)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Godot-4"))
        .flat_map(|e| fs::read_dir(e.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.starts_with("Godot_v4.") && n.ends_with(".exe") && !n.ends_with("_console.exe")
            })
        })
        .max()
        .context("Set ZERO_GODOT_EXE to your Godot 4 executable.")
}

// Godot uses its dummy renderer with --headless. Bind the real renderer to a
// private desktop, never switching the input desktop or showing an app window there.
#[cfg(windows)]
fn render_hidden(engine: &Path, args: &[&str]) -> Result<()> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::{
            StationsAndDesktops::{CloseDesktop, CreateDesktopW},
            Threading::*,
        },
    };
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let exe = engine.to_str().context("Godot path requires UTF-8.")?;
    let mut desktop = wide(&format!("ZeroStudio-{}", Uuid::new_v4()));
    // All arguments here are fixed switches, numbers or canonical Windows paths.
    let mut line = wide(
        &std::iter::once(exe)
            .chain(args.iter().copied())
            .map(|arg| format!("\"{arg}\""))
            .collect::<Vec<_>>()
            .join(" "),
    );
    let mut process = PROCESS_INFORMATION::default();
    let info = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: 0,
        ..Default::default()
    };
    // SAFETY: all strings are terminated and live through the call. The new
    // desktop and the child handles are closed on the success and failure paths.
    unsafe {
        let handle = CreateDesktopW(
            desktop.as_ptr(),
            null(),
            null(),
            0,
            0x0002 | 0x0001 | 0x0080,
            null(),
        );
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        if CreateProcessW(
            wide(exe).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW,
            null(),
            null(),
            &info,
            &mut process,
        ) == 0
        {
            let error = std::io::Error::last_os_error();
            CloseDesktop(handle);
            return Err(error.into());
        }
        CloseHandle(process.hThread);
        let ok = WaitForSingleObject(process.hProcess, 60_000) == WAIT_OBJECT_0;
        if !ok {
            TerminateProcess(process.hProcess, 1);
            WaitForSingleObject(process.hProcess, 3000);
        }
        CloseHandle(process.hProcess);
        CloseDesktop(handle);
        ensure!(ok, "Gameplay preview timed out.");
    }
    Ok(())
}
