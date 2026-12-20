//! Isolated desktop performance runs. No control listener exists on a normal launch.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};

pub fn profile() -> Result<Option<PathBuf>, String> {
    let Ok(mode) = std::env::var("ZERO_BENCH") else {
        return Ok(None);
    };
    if !matches!(mode.as_str(), "A" | "B" | "C" | "D") {
        return Err("Invalid benchmark mode".into());
    }
    let path = PathBuf::from(
        std::env::var_os("ZERO_BENCH_DIR").ok_or("Missing isolated benchmark directory")?,
    );
    if !path.is_absolute() || !path.is_dir() || path.parent().is_none() {
        return Err("Use an existing absolute benchmark directory.".into());
    }
    Ok(Some(path))
}

pub fn marker(dir: &Path, file: &str, data: Value) -> Result<(), String> {
    let tmp = dir.join(format!("{file}.tmp"));
    fs::write(&tmp, data.to_string())
        .and_then(|_| fs::rename(tmp, dir.join(file)))
        .map_err(|e| e.to_string())
}
pub fn ready(dir: &Path, app_data: &Path) -> Result<(), String> {
    if dir.join("ready").exists() {
        return marker(dir, "restored", json!({}));
    }
    marker(dir, "ready", json!({}))?;
    // Count records separately from the measured first-paint interval.
    let db = app_data.join("bench-session.sqlite");
    if matches!(std::env::var("ZERO_BENCH").as_deref(), Ok("C" | "D")) {
        let dir = dir.to_owned();
        std::thread::spawn(move || {
            // On first launch the independent writer may still be seeding the database.
            for _ in 0..200 {
                if let Ok(db) = rusqlite::Connection::open_with_flags(
                    &db,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                ) {
                    let sql="SELECT (SELECT COUNT(*) FROM projects),(SELECT COUNT(*) FROM threads),
                    (SELECT COUNT(*) FROM messages), (SELECT MAX(n) FROM (SELECT COUNT(*) n FROM messages GROUP BY thread_id))";
                    if let Ok(counts) = db.query_row(sql, [], |r| {
                        Ok(json!({
                           "projects":r.get::<_,i64>(0)?,"threads":r.get::<_,i64>(1)?,
                           "messages":r.get::<_,i64>(2)?,"longestThread":r.get::<_,i64>(3)?
                        }))
                    }) {
                        if marker(&dir, "ready", counts).is_ok() {
                            break;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
    Ok(())
}
pub fn watch(app: &AppHandle, dir: PathBuf) {
    let app = app.clone();
    let synthetic = std::env::var("ZERO_BENCH").as_deref() == Ok("C");
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        if dir.join("quit").exists() {
            crate::desktop::quit_app(&app);
            break;
        }
        if synthetic && dir.join("stream").exists() {
            let duration = fs::read_to_string(dir.join("stream"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            if let Some(ms) = duration {
                let _ = fs::remove_file(dir.join("stream"));
                stream(app.clone(), ms.min(60_000));
            }
        }
        if fs::remove_file(dir.join("tray")).is_ok() {
            let _ = fs::remove_file(dir.join("restored"));
            let _ = crate::desktop::to_tray(&app);
            for _ in 0..100 {
                if app.get_webview_window("main").is_none() {
                    let _ = marker(&dir, "tray-ready", json!({}));
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        if fs::remove_file(dir.join("restore")).is_ok() {
            let _ = fs::remove_file(dir.join("tray-ready"));
            crate::desktop::activate(&app, None);
        }
    });
}

fn stream(app: AppHandle, duration: u64) {
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut seq = 0;
        let mut text = String::from("**Synthetic stream**\n\n");
        while start.elapsed() < Duration::from_millis(duration) {
            seq += 1;
            text.push_str(if seq % 20 == 0 {
                " checked.\n\n"
            } else {
                " token"
            });
            let event = json!({"kind":"message","seq":seq,"threadId":"fixture-thread-0",
                "message":{"id":"fixture-stream","threadId":"fixture-thread-0","role":"assistant",
                "seq":10001,"status":"running","text":text}});
            if app.emit_to("main", "zero:session", event).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}
