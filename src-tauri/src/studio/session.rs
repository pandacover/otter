//! The scene outlives the canvas. Only an explicit new/open or recovery swaps workers.
use super::*;
use tauri::Emitter;

static OPENING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) fn notify(event: &str, owner: &str) {
    if let Some(app) = APP.get() {
        let _ = app.emit_to("main", event, json!({"threadId":owner}));
    }
}

fn active_link() -> Option<Arc<Link>> {
    ACTIVE.lock().unwrap().clone()
}

// Scene changes and camera movements are visible even when the agent is
// still inside its tool call. The canvas also polls for intermediate frames.
pub(super) fn changed(link: &Link) {
    notify("zero:studio-changed", &link.owner);
}

fn project_file(root: &Path, params: &Value, full: bool, save: bool) -> Result<PathBuf> {
    let value = params["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Provide params.path.")?;
    let name = root.join(value);
    let path = if save {
        ensure!(
            assets::extension(&name) == "blend" && !name.exists(),
            "Choose an unused .blend path."
        );
        name.parent()
            .context("Choose a folder.")?
            .canonicalize()?
            .join(name.file_name().context("Choose a file.")?)
    } else {
        name.canonicalize()
            .context("Could not open the requested model.")?
    };
    ensure!(
        full || path.starts_with(root.canonicalize()?),
        "Choose a path in this project."
    );
    Ok(path)
}

fn ready(link: &Link) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let state = link.status(&Value::Null, false)?;
        match state["phase"].as_str() {
            Some("online") => return Ok(state),
            Some("starting") if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(80))
            }
            _ => bail!(
                "{}",
                state["error"]
                    .as_str()
                    .unwrap_or("Blender is still starting. Check session status.")
            ),
        }
    }
}

pub(super) fn begin(
    thread: &str,
    action: &str,
    previous: Option<&Link>,
    source: Option<PathBuf>,
) -> Result<Value> {
    let restored = if matches!(action, "ensure" | "resume" | "recover") {
        checkpoints::resume_latest(thread, previous)?.is_some()
    } else {
        false
    };
    if !restored {
        ensure!(
            action != "resume" && action != "recover",
            "No saved scene available to resume."
        );
        start_session(thread, "background", source, None, None, previous)?;
    }
    let link = active_link().context("Studio stopped during startup.")?;
    ensure!(link.owner == thread, "The active scene changed.");
    let state = ready(&link)?;
    if !restored {
        link.checkpoint(&state, "Initial scene", true, None)?;
    }
    if state["snapshot"].as_str().unwrap_or_default().is_empty() && state["mode"] == "OBJECT" {
        // An empty scene can still be edited through Blender even when there
        // is nothing to draw yet. The next geometry edit publishes a preview.
        let cmd = json!({"op":"sync","ticket":state["ticket"],"scene":state["scene"],"file":state["file"]});
        if let Err(error) = link.command(cmd, None) {
            tracing::warn!(%error,"Initial Studio preview pending");
        }
    }
    if action != "recover" {
        notify("zero:studio-started", thread);
    }
    changed(&link);
    ready(&link)
}

pub(crate) async fn ensure_agent_session(
    thread: &str,
    root: &Path,
    full: bool,
    action: &str,
    params: &Value,
) -> Result<Value, String> {
    let _starting = OPENING.lock().await;
    let (thread, root, action, params) = (
        thread.to_owned(),
        root.to_owned(),
        action.to_owned(),
        params.clone(),
    );
    let previous = active_link();
    let _permit = if let Some(link) = previous
        .as_ref()
        .filter(|l| l.owner == thread && action != "status")
    {
        Some(link.queue.clone().lock_owned().await)
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        operate(&thread, &root, full, &action, &params, previous.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

fn operate(
    thread: &str,
    root: &Path,
    full: bool,
    action: &str,
    params: &Value,
    previous: Option<&Link>,
) -> Result<Value> {
    if action == "status" {
        let status = match previous {
            Some(link) if link.admits(thread) => link.status(&Value::Null, true)?,
            Some(_) => json!({"phase":"occupied"}),
            None => json!({"phase":"offline"}),
        };
        let connected = status["phase"] == "online";
        return Ok(json!({
            "connected":connected, "phase":status["phase"],
            "ready":connected && status["busy"] == false
        }));
    }
    ensure!(
        matches!(action, "new" | "open" | "ensure" | "resume" | "save"),
        "Use new, open, ensure, resume, save or status."
    );
    let source = if action == "open" {
        Some(project_file(root, params, full, false)?)
    } else {
        None
    };
    if let Some(link) = previous {
        ensure!(
            link.owner == thread,
            "Another conversation has the active scene. Return to it before switching projects."
        );
        if link.exited()? {
            ensure!(
                action != "save",
                "Blender stopped before saving. Resume the scene first."
            );
            let recovery = if action == "ensure" {
                "recover"
            } else {
                action
            };
            return begin(thread, recovery, Some(link), source);
        }
        let state = ready(link)?;
        if matches!(action, "ensure" | "resume") {
            return Ok(state);
        }
        if action == "save" {
            let dest = project_file(root, params, full, true)?;
            return link.command(json!({"op":"copy","destination":dest,"ticket":state["ticket"],"file":state["file"],"scene":state["scene"]}),None);
        }
        ensure!(
            state["headless"] == true,
            "A desktop scene is already open."
        );
        link.checkpoint(&state, "Before changing scenes", true, None)?;
    } else {
        ensure!(
            action != "save",
            "Open or resume the scene before saving a copy."
        );
    }
    begin(thread, action, previous, source)
}

// Observe actual process exit. A long render or a stale heartbeat alone is
// never grounds for replaying an edit or replacing a working Blender process.
pub(super) async fn recover(link: Arc<Link>) {
    let _starting = OPENING.lock().await;
    if !active_link().is_some_and(|l| Arc::ptr_eq(&l, &link))
        || QUITTING.load(Ordering::Acquire)
        || link.path("stop").exists()
    {
        return;
    }
    let _permit = link.queue.clone().lock_owned().await;
    if link.path("stop").exists() || QUITTING.load(Ordering::Acquire) {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(error) = begin(&link.owner, "recover", Some(&link), None) {
            tracing::warn!(%error,"Could not restore Studio automatically");
        }
    })
    .await;
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires background Blender"]
async fn resume_after_worker_exit() {
    let _serial = super::tests::SERIAL.lock().await;
    let vault = tempfile::tempdir().unwrap();
    *checkpoints::TEST_ROOT.lock().unwrap() = Some(vault.path().to_owned());
    let owner = "studio-auto";
    let session = |action| ensure_agent_session(owner, vault.path(), true, action, &Value::Null);
    let state = session("ensure").await.unwrap();
    assert_eq!(state["collab"]["live"], true);
    let link = active_link().unwrap();
    {
        let _saving = link.pending.lock().unwrap();
        let status = operate(
            owner,
            vault.path(),
            true,
            "status",
            &Value::Null,
            Some(&link),
        )
        .unwrap();
        assert_eq!(status["connected"], true);
        assert_eq!(status["ready"], false);
    }
    assert_eq!(session("status").await.unwrap()["ready"], true);
    let cube = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "Cube")
        .unwrap();
    let edit = json!({"op":"edit","session":state["session"],"scene":state["scene"],
        "file":state["file"],"ticket":state["ticket"],"epoch":state["collab"]["epoch"],
        "name":"Cube","uid":cube["uid"],"stamp":cube["stamp"],
        "edit":{"kind":"location","value":[2,0,0]}});
    // A pick and the automatic comparison must use the very same private
    // frame and pixels. The camera must not refit after the cube moves.
    let mut view = edit.clone();
    view["op"] = json!("view");
    view["params"] = json!({"angle":"front","resolution":128,"frame":3});
    let image = agent(owner, view.clone()).await.unwrap();
    view["op"] = json!("study");
    view["tool"] = json!("modeling");
    view["params"] = json!({"action":"brush","brush":"grab","delta":[0,0,0.1],
        "radius":2,"pixel":[64,64],"viewId":image["viewId"]});
    let hit = agent(owner, view).await.unwrap();
    assert_eq!(hit["hit"]["frame"], 3);
    assert_ne!(hit["image"], image["image"]);
    let changed = agent_in(owner, edit, vault.path(), true).await.unwrap();
    assert_eq!(changed["feedback"]["before"], image["image"]);
    assert_eq!(changed["feedback"]["lens"], image["lens"]);
    assert_eq!(state["session"], changed["session"]);
    let previous = active_link().unwrap();
    let deadline = Instant::now() + Duration::from_secs(25);
    while previous.recovery_due.lock().unwrap().is_some() {
        assert!(Instant::now() < deadline, "No automatic save appeared");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    {
        let mut worker = previous.child.lock().unwrap();
        let child = worker.as_mut().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
    }
    recover(previous).await;
    let resumed = session("ensure").await.unwrap();
    assert_ne!(resumed["session"], state["session"]);
    assert_eq!(resumed["source"], state["source"]);
    assert_eq!(resumed["file"], state["file"]);
    assert!(resumed["objects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["name"] == "Cube" && o["location"][0].as_f64() == Some(2.0)));
    assert_eq!(resumed["collab"]["live"], true);
    call(
        owner,
        json!({"op":"disconnect","session":resumed["session"]}),
    )
    .await
    .unwrap();
    *checkpoints::TEST_ROOT.lock().unwrap() = None;
}
