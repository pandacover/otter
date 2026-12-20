//! Only the main application's command router may call this module.
//! We never grant the webview generic updater permissions or accept a download URL.
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

static INSTALL: Mutex<()> = Mutex::const_new(());

fn valid_asset(version: &str, url: &str) -> bool {
    url == format!(
        "https://github.com/pandacover/otter/releases/download/v{version}/Zero_{version}_x64-setup.exe"
    )
}

fn require_idle(app: &AppHandle) -> Result<(), String> {
    if crate::can_exit(app) {
        Ok(())
    } else {
        Err("Finish or stop active tasks before updating Zero.".into())
    }
}

// The Windows updater exits on success. If the installer cannot start, allow
// normal app commands again. Never hold a checkout lock while awaiting I/O.
struct Handoff<'a>(&'a AtomicBool);

impl<'a> Handoff<'a> {
    fn begin(quitting: &'a AtomicBool) -> Result<Self, String> {
        quitting
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "Zero is already closing.")?;
        Ok(Self(quitting))
    }
}

impl Drop for Handoff<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

async fn available(app: &AppHandle) -> Result<Option<Update>, String> {
    let updater = app
        .updater_builder()
        // A single unreachable release CDN address can consume more than
        // 20 seconds on Windows. Allow the client to try the next address.
        .timeout(Duration::from_secs(90))
        // Tauri's default hook hides all windows and drops the tray before
        // ShellExecuteW reports success. Leave them intact on launch failure.
        // Windows exits the process immediately after a successful handoff.
        .on_before_exit(|| {})
        .build()
        .map_err(|_| "The update configuration is invalid.")?;
    let result = updater.check().await.map_err(|error| match error {
        tauri_plugin_updater::Error::Reqwest(e) if e.is_timeout() => {
            "GitHub took too long to respond. Check your connection and try again."
        }
        _ => "Could not read Zero’s release feed. Check your connection and try again.",
    })?;
    if let Some(update) = &result {
        if !valid_asset(&update.version, update.download_url.as_str()) {
            return Err("Unexpected Windows installer location. Update cancelled.".into());
        }
    }
    Ok(result)
}

pub async fn dispatch(
    app: AppHandle,
    _dir: PathBuf,
    action: String,
    payload: Value,
) -> Result<Value, String> {
    let current = app.package_info().version.to_string();
    match action.as_str() {
        "version" => Ok(json!(current)),
        "check" => {
            let update = available(&app).await?;
            Ok(json!({
                "current": current,
                "available": update.as_ref().map(|u| &u.version),
                "notes": update.as_ref().and_then(|u| u.body.as_deref()).unwrap_or("").chars().take(1200).collect::<String>(),
            }))
        }
        "install" => {
            let _exclusive = INSTALL
                .try_lock()
                .map_err(|_| "Update already in progress.")?;
            require_idle(&app)?;
            // The selected release may have been removed or replaced since the check.
            let mut update = available(&app)
                .await?
                .filter(|u| Some(u.version.as_str()) == payload["version"].as_str())
                .ok_or("The available release changed. Check for updates again.")?;
            update.timeout = Some(Duration::from_secs(180));
            let mut received = 0_u64;
            let mut last_percent = 0;
            let bytes = update
                .download(
                    |chunk, total| {
                        received += chunk as u64;
                        if let Some(total) = total.filter(|n| *n > 0) {
                            let percent = (received.saturating_mul(100) / total).min(100);
                            if percent > last_percent {
                                last_percent = percent;
                                let _ = app.emit_to("main", "zero:updates", percent);
                            }
                        }
                    },
                    || {},
                )
                .await
                .map_err(|_| "Could not download or verify this release. Nothing was installed.")?;
            // The task list may have changed during the download. Windows exits immediately
            // when the updater launches the signed installer, which restarts the new build.
            require_idle(&app)?;
            let desktop = app.state::<crate::Desktop>();
            let _handoff = Handoff::begin(&desktop.quitting)?;
            let _pause_writers = crate::lease::freeze_for_update()?;
            update.install(bytes).map_err(|_| {
                "Could not launch the verified installer. Close other copies of Zero and retry."
            })?;
            Ok(Value::Null)
        }
        _ => Err("Unknown update action.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_installer_releases_guard_without_clearing_another_quit() {
        let quitting = AtomicBool::new(false);
        let guard = Handoff::begin(&quitting).unwrap();
        assert!(Handoff::begin(&quitting).is_err());
        assert!(quitting.load(Ordering::SeqCst));
        drop(guard);
        assert!(!quitting.load(Ordering::SeqCst));
    }

    #[test]
    fn release_asset_is_bound_to_this_repo_version_and_platform() {
        let asset =
            "https://github.com/pandacover/otter/releases/download/v1.2.3/Zero_1.2.3_x64-setup.exe";
        assert!(valid_asset("1.2.3", asset));
        assert!(!valid_asset("1.2.4", asset));
        for other in [
            asset.replace("https:", "http:"),
            asset.replace("otter", "another"),
            asset.replace("x64", "arm64"),
            format!("{asset}?redirect"),
        ] {
            assert!(!valid_asset("1.2.3", &other));
        }
    }

    #[test]
    fn updater_contract_enforces_signed_versions() {
        let config: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &config["plugins"]["updater"];
        assert_eq!(updater["requireSignedVersion"], true);
        assert_eq!(
            updater["endpoints"],
            json!(["https://github.com/pandacover/otter/releases/latest/download/latest.json"])
        );
        assert_eq!(config["bundle"]["targets"], json!(["nsis"]));
        assert_eq!(
            config["bundle"]["windows"]["nsis"]["installMode"],
            "currentUser"
        );
        assert_eq!(updater["windows"]["installMode"], "passive");
    }
}
