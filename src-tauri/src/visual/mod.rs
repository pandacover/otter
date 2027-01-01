//! Preview windows deliberately bypass Tauri's WebviewBuilder, protocol and IPC.
mod native;
mod policy;

use anyhow::{anyhow, bail, ensure, Context, Result};
use native::{Command, Proxy};
use policy::Page;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Mutex, thread, time::Duration};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

struct Session {
    id: Uuid,
    proxy: Option<Proxy>,
    closing: bool,
}

static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);

fn size(payload: &Value) -> Result<(u32, u32)> {
    let width = payload["width"]
        .as_u64()
        .context("Enter a whole number for width.")?;
    let height = payload["height"]
        .as_u64()
        .context("Enter a whole number for height.")?;
    ensure!(
        (240..=3840).contains(&width) && (200..=2160).contains(&height),
        "Choose a width of 240–3840 and height of 200–2160."
    );
    Ok((width as u32, height as u32))
}

fn clear(id: Uuid) {
    if let Ok(mut guard) = ACTIVE.lock() {
        if guard.as_ref().is_some_and(|s| s.id == id) {
            *guard = None;
        }
    }
}

fn cleanup(profile: tempfile::TempDir) {
    // WebView2 may release its profile locks shortly after Controller.Close.
    for _ in 0..20 {
        if fs::remove_dir_all(profile.path()).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(250));
    }
    if profile.close().is_err() {
        tracing::warn!("A temporary WebView2 profile remained locked after preview teardown");
    }
}

fn open(app: AppHandle, id: Uuid, page: Page, size: (u32, u32)) -> Result<Value> {
    let parent = app
        .get_webview_window("main")
        .context("Window closed")?
        .hwnd()?
        .0 as isize;
    let profile = tempfile::Builder::new().prefix("zero-preview-").tempdir()?;
    let mut guard = ACTIVE
        .lock()
        .map_err(|_| anyhow!("Preview unavailable. Restart Zero."))?;
    ensure!(guard.is_none(), "Close the previous preview first.");
    *guard = Some(Session {
        id,
        proxy: None,
        closing: false,
    });
    drop(guard);
    let worker = thread::Builder::new()
        .name("zero-preview".into())
        .spawn(move || {
            let emit = |mut event: Value| {
                event["id"] = json!(id);
                let _ = app.emit_to("main", "zero:visual", event);
            };
            let registered = |proxy| {
                let Ok(mut guard) = ACTIVE.lock() else {
                    return false;
                };
                let Some(owner) = guard.as_mut().filter(|s| s.id == id && !s.closing) else {
                    return false;
                };
                owner.proxy = Some(proxy);
                true
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                native::run(profile.path(), page, size, Some(parent), registered, emit)
            }));
            clear(id);
            match result {
                Ok(Ok(())) => emit(json!({"kind":"closed"})),
                _ => emit(json!({
                    "kind":"error",
                    "message":"Preview failed. Update Windows WebView2 and try again."
                })),
            }
            cleanup(profile);
        });
    if worker.is_err() {
        clear(id);
        bail!("Could not start the preview window.")
    }
    Ok(Value::Null)
}

fn control(id: Uuid, command: Command) -> Result<Value> {
    let mut guard = ACTIVE.lock().map_err(|_| anyhow!("Preview unavailable."))?;
    let session = guard
        .as_mut()
        .filter(|s| s.id == id)
        .context("Preview closed. Open it again.")?;
    if matches!(command, Command::Close) {
        session.closing = true;
        if session.proxy.is_none() {
            return Ok(Value::Null);
        }
    }
    session
        .proxy
        .as_ref()
        .context("The preview is still opening.")?
        .send_event(command)
        .map_err(|_| anyhow!("Preview closed."))?;
    Ok(Value::Null)
}

/// Close the isolated child when its trusted host is destroyed.
pub fn shutdown() {
    let id = ACTIVE
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|s| s.id));
    if let Some(id) = id {
        let _ = control(id, Command::Close);
    }
}

fn handle(app: AppHandle, action: &str, payload: Value) -> Result<Value> {
    if action == "render" {
        return policy::answer(payload["html"].as_str().unwrap_or_default()).map(Value::String);
    }
    let id = Uuid::parse_str(payload["id"].as_str().unwrap_or_default())
        .context("Missing preview ID.")?;
    let command = match action {
        "open" => {
            let page = match payload["mode"].as_str() {
                Some("live") => Page::Live(policy::address(
                    payload["url"].as_str().unwrap_or_default(),
                )?),
                Some("answer") => Page::Answer(policy::answer(
                    payload["html"].as_str().unwrap_or_default(),
                )?),
                _ => bail!("Choose a URL or HTML answer."),
            };
            return open(app, id, page, size(&payload)?);
        }
        "close" => Command::Close,
        "focus" => Command::Focus,
        "reload" => Command::Reload,
        "pick" => Command::Pick,
        "cancel" => Command::Cancel,
        "hide" => Command::Hide,
        "place" => {
            let bounds = app
                .get_webview_window("main")
                .context("Window closed")?
                .inner_size()?;
            let pixels = |key: &str| {
                payload[key]
                    .as_u64()
                    .and_then(|v| i32::try_from(v).ok())
                    .context("Invalid preview position")
            };
            let x = pixels("x")?;
            let y = pixels("y")?;
            let width = pixels("width")?;
            let height = pixels("height")?;
            let zoom = payload["zoom"].as_f64().context("Missing preview scale")?;
            ensure!(
                width > 0 && height > 0 && (0.1..=2.0).contains(&zoom),
                "Invalid preview dimensions"
            );
            if x.saturating_add(width) > bounds.width as i32
                || y.saturating_add(height) > bounds.height as i32
            {
                Command::Hide
            } else {
                Command::Place {
                    x,
                    y,
                    width,
                    height,
                    zoom,
                }
            }
        }
        _ => bail!("Unknown visual action."),
    };
    control(id, command)
}

pub async fn dispatch(
    app: AppHandle,
    _dir: PathBuf,
    action: String,
    payload: Value,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        handle(app, &action, payload).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Visual action interrupted.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewport_limits() {
        assert!(size(&json!({"width":0,"height":400})).is_err());
        assert!(size(&json!({"width":700,"height":2161})).is_err());
        assert!(size(&json!({"width":700,"height":-1})).is_err());
        assert_eq!(
            size(&json!({"width":390,"height":844})).unwrap(),
            (390, 844)
        );
    }
}
