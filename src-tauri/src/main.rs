#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod automation;
mod desktop;
mod git;
mod lab;
mod lease;
mod session;
mod studio;
mod updates;
mod visual;

use desktop::Desktop;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Listener, Manager, RunEvent, WindowEvent};

fn can_exit(_: &AppHandle) -> bool {
    !lease::active() && !session::active() && !automation::running()
}
fn busy(app: &AppHandle) -> bool {
    !can_exit(app) || automation::active() || studio::active()
}

// Keep large model buffers out of serde_json, the task journal and base64.
#[tauri::command]
async fn studio_preview(
    window: tauri::WebviewWindow,
    thread_id: String,
    session: String,
    snapshot: String,
) -> Result<tauri::ipc::Response, String> {
    if window.label() != "main" || window.state::<Desktop>().quitting.load(Ordering::SeqCst) {
        return Err("Studio is unavailable.".into());
    }
    studio::preview(&thread_id, &session, &snapshot)
        .await
        .map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn studio_sample(
    window: tauri::WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> Result<Value, String> {
    if window.label() != "main" || window.state::<Desktop>().quitting.load(Ordering::SeqCst) {
        return Err("Studio is unavailable.".into());
    }
    let id = request
        .headers()
        .get("x-zero-thread")
        .and_then(|s| s.to_str().ok())
        .ok_or("Missing task.")?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected a binary model.".into());
    };
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("Sample too large.".into());
    }
    session::studio_task(id, None).await?;
    studio::import(id, bytes.clone()).await
}

#[tauri::command]
async fn dispatch(
    window: tauri::WebviewWindow,
    app: AppHandle,
    service: String,
    action: String,
    payload: Value,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("Only the workspace may issue commands.".into());
    }
    let state = app.state::<Desktop>();
    let dir = state.dir.clone();
    if state.quitting.load(Ordering::SeqCst) {
        return Err("Zero is closing.".into());
    }
    match service.as_str() {
        "shell" => desktop::dispatch(app, &action, payload).await,
        "session" => session::dispatch(app, dir, action, payload).await,
        "automation" => automation::dispatch(app, dir, action, payload).await,
        "git" => {
            if matches!(action.as_str(), "before" | "after") || action.starts_with("rewind") {
                return Err("Snapshots are managed by the engine.".into());
            }
            git::dispatch(app, dir, action, payload).await
        }
        "studio" => {
            let id = payload["threadId"]
                .as_str()
                .ok_or("Missing task.")?
                .to_owned();
            if !matches!(action.as_str(), "status" | "canvasActivity" | "disconnect") {
                let guests = (action == "collab")
                    .then(|| payload["guests"].as_array())
                    .flatten();
                let project = session::studio_task(&id, guests.map(Vec::as_slice)).await?;
                if matches!(
                    action.as_str(),
                    "designs" | "design" | "saveDesign" | "setDesign" | "deleteDesign"
                ) {
                    return studio::visuals::designs(project, &id, &action, payload).await;
                }
                if matches!(
                    action.as_str(),
                    "memory" | "saveMemory" | "savePins" | "templates" | "saveTemplates"
                ) {
                    return studio::memory::call(project, &id, &action, payload).await;
                }
            }
            let mut body = payload;
            body["op"] = Value::String(action);
            studio::call(&id, body).await
        }
        "visual" => visual::dispatch(app, dir, action, payload).await,
        "updates" => updates::dispatch(app, dir, action, payload).await,
        _ => Err("Unknown workspace service.".into()),
    }
}

fn smoke_profile() -> Option<std::path::PathBuf> {
    #[cfg(feature = "smoke-test")]
    if let Some(path) = std::env::var_os("ZERO_SMOKE_DIR") {
        return Some(path.into());
    }
    None
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let bench = lab::profile()?;
    let dir = match &bench {
        Some(path) => path.parent().unwrap().join("app"),
        None => smoke_profile().unwrap_or(app.path().app_local_data_dir()?),
    };
    std::fs::create_dir_all(&dir)?;
    app.manage(Desktop::new(dir.clone(), bench.clone()));
    if let Some(work) = bench {
        lab::watch(app.handle(), work);
    }
    let mode = std::env::var("ZERO_BENCH").unwrap_or_default();
    if mode != "B" {
        session::init(app.handle(), &dir)?;
        automation::init(app.handle(), &dir)?;
    }
    studio::init(app.handle().clone());
    desktop::setup_tray(app.handle())?;
    let handle = app.handle().clone();
    app.listen("zero:automation", move |event| {
        let Ok(p) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        let body = match p["kind"].as_str() {
            Some("waiting" | "failed" | "partial" | "timeout" | "needs review" | "blocked") => {
                "A project action needs attention."
            }
            Some("completed") => "A project action finished.",
            Some("pr-failure" | "pr-paused") => "A watched pull request needs attention.",
            Some("pr-merged" | "pr-closed") => "A watched pull request has closed.",
            _ => return,
        };
        let _ = desktop::toast(
            &handle,
            "Zero",
            body,
            p["threadId"].as_str().map(str::to_owned),
        );
    });
    let handle = app.handle().clone();
    app.listen("zero:session", move |event| {
        if !handle.state::<Desktop>().tray.load(Ordering::Relaxed) {
            return;
        }
        let Ok(p) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        let body = match p["kind"].as_str() {
            Some("request") => "A task needs your input.",
            Some("error") => "A task needs attention.",
            Some("changed")
                if matches!(
                    p["status"].as_str(),
                    Some("completed" | "stopped" | "partial" | "failed")
                ) =>
            {
                "A task has finished."
            }
            _ => return,
        };
        let id = p["threadId"]
            .as_str()
            .or_else(|| p["request"]["threadId"].as_str());
        let _ = desktop::toast(&handle, "Zero", body, id.map(str::to_owned));
    });
    desktop::open(app.handle(), None)?;
    Ok(())
}

fn main() {
    if session::run_helper() {
        return;
    }
    if std::env::var("ZERO_BENCH").as_deref() == Ok("A") {
        if let Ok(Some(dir)) = lab::profile() {
            if lab::marker(&dir, "ready", json!({})).is_ok() {
                while !dir.join("quit").exists() {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
        return;
    }
    let mut builder = tauri::Builder::default();
    if std::env::var_os("ZERO_BENCH").is_none() && smoke_profile().is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            desktop::activate(app, None)
        }));
    }
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![dispatch, studio_preview, studio_sample])
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished)
                && std::env::var("ZERO_BENCH").as_deref() == Ok("B")
            {
                let state = webview.state::<Desktop>();
                if let Some(dir) = &state.bench {
                    let _ = lab::ready(dir, &state.dir);
                }
            }
        })
        .setup(setup)
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let state = window.state::<Desktop>();
            match event {
                WindowEvent::CloseRequested { api, .. }
                    if !state.quitting.load(Ordering::SeqCst) =>
                {
                    if state.ready.load(Ordering::SeqCst) {
                        api.prevent_close();
                        let _ = window.emit(
                            "zero:shell",
                            json!({"kind":"close","busy":busy(window.app_handle()),"studio":studio::active()}),
                        );
                    } else if busy(window.app_handle()) {
                        api.prevent_close();
                        let _ = desktop::to_tray(window.app_handle());
                    }
                }
                WindowEvent::Destroyed => {
                    state.ready.store(false, Ordering::SeqCst);
                    visual::shutdown();
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("Failed to start Zero");
    app.run(|app, event| match event {
        RunEvent::ExitRequested {
            api, code: None, ..
        } if app.state::<Desktop>().tray.load(Ordering::SeqCst) => api.prevent_exit(),
        RunEvent::Exit if std::env::var("ZERO_BENCH").as_deref() != Ok("B") => {
            studio::shutdown();
            automation::shutdown();
            session::shutdown();
        }
        _ => {}
    });
}
