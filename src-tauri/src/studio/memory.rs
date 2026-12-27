//! Human-authored project direction and per-source surface annotations.
//! The project is resolved by the session service. Agents only see a bounded
//! read-only projection of this document during inspection.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Write;

static WRITER: Mutex<()> = Mutex::new(());

fn load(path: &Path) -> Result<Value> {
    if !path.try_exists()? {
        return Ok(json!({"revision":"","memory":"","pins":[]}));
    }
    let doc = read_json(path)?;
    ensure!(
        doc["revision"].is_string() && doc["memory"].is_string() && doc["pins"].is_array(),
        "Invalid Studio notes. The original was preserved."
    );
    Ok(doc)
}

fn save(path: &Path, mut doc: Value, payload: &Value, pins: bool) -> Result<Value> {
    ensure!(
        doc["revision"] == payload["revision"],
        "Notes changed. Reopen Studio before saving."
    );
    if pins {
        let items = payload["pins"].as_array().context("Invalid pins.")?;
        ensure!(
            items.len() <= 128,
            "Resolve a pin before adding more than 128."
        );
        for item in items {
            ensure!(
                item["text"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && s.chars().count() <= 1000)
                    && item["name"].is_string()
                    && item["frame"].is_i64()
                    && (item["worldAtCapture"].is_null()
                        || item["worldAtCapture"]
                            .as_array()
                            .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_number)))
                    && (item["marker"].is_null()
                        || item["marker"]
                            .as_u64()
                            .is_some_and(|n| (1..=32).contains(&n)))
                    && item["face"]
                        .as_array()
                        .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_u64))
                    && item["weights"]
                        .as_array()
                        .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_number)),
                "Check the surface pin and keep notes within 1,000 characters."
            );
        }
        doc["pins"] = payload["pins"].clone();
    } else {
        let text = payload["memory"]
            .as_str()
            .context("Missing project direction.")?
            .trim();
        ensure!(text.chars().count() <= 4000, "Use up to 4,000 characters.");
        doc["memory"] = json!(text);
    }
    persist(path, doc)
}

pub(super) fn persist(path: &Path, mut doc: Value) -> Result<Value> {
    doc["revision"] = json!(Uuid::new_v4());
    let bytes = serde_json::to_vec(&doc)?;
    ensure!(bytes.len() <= 1024 * 1024, "Studio document exceeds 1 MiB.");
    let dir = path.parent().context("Missing Studio directory.")?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(doc)
}

fn access(project: &str, thread: &str, action: &str, payload: &Value) -> Result<Value> {
    let link = ACTIVE
        .lock()
        .unwrap()
        .clone()
        .context("Studio disconnected.")?;
    ensure!(
        link.admits(thread) && payload["session"] == link.id,
        "Studio access ended."
    );
    let header = link.preflight(payload)?;
    let owner = link.owner == thread;
    ensure!(
        link.admits(thread) && (owner || action != "saveMemory"),
        "Studio access ended."
    );
    let scope = if project.starts_with("scratch/") {
        format!("scratch/{}", link.owner)
    } else {
        project.to_owned()
    };
    let dir = APP
        .get()
        .context("Studio not initialized.")?
        .path()
        .app_data_dir()?
        .join("studio")
        .join("notes")
        .join(format!("{:x}", Sha256::digest(scope)));
    let key = json!([header["source"], header["scene"], header["file"]]);
    let pin_path = dir.join(format!("{:x}.json", Sha256::digest(key.to_string())));
    let _guard = WRITER.lock().unwrap();
    if matches!(action, "templates" | "saveTemplates") {
        ensure!(owner, "Only the owner can manage workflow templates.");
        return recipes::access(&dir.join("workflows.json"), action, payload);
    }
    let path = dir.join("direction.json");
    let mut doc = load(&path)?;
    let mut pins = load(&pin_path)?;
    if action == "saveMemory" {
        doc = save(&path, doc, payload, false)?;
    } else if action == "savePins" {
        ensure!(
            payload["snapshot"] == header["snapshot"],
            "Preview changed. Refresh before saving surface pins."
        );
        let old = pins["pins"].as_array().context("Invalid saved pins.")?;
        let next = payload["pins"].as_array().context("Invalid pins.")?;
        let mut ids = std::collections::HashSet::new();
        ensure!(
            next.len() <= 128
                && next.iter().all(|p| {
                    p["id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && ids.insert(id))
                        && p["scene"] == header["scene"]
                        && p["file"] == header["file"]
                        && (p["author"] == thread || old.contains(p))
                }),
            "Invalid pin identity."
        );
        ensure!(
            owner
                || old
                    .iter()
                    .all(|p| p["author"] == thread || next.contains(p)),
            "Only the owner can remove another task's pin."
        );
        pins = save(&pin_path, pins, payload, true)?;
    }
    doc["pinRevision"] = pins["revision"].take();
    doc["pins"] = pins["pins"].take();
    Ok(doc)
}

pub(crate) async fn call(
    project: String,
    thread: &str,
    action: &str,
    payload: Value,
) -> Result<Value, String> {
    let (thread, action) = (thread.to_owned(), action.to_owned());
    tokio::task::spawn_blocking(move || access(&project, &thread, &action, &payload))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
#[test]
fn stale_notes_never_overwrite_another_task() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("direction.json");
    let draft = json!({"revision":"","memory":"Keep the amber rim light"});
    let saved = save(&path, load(&path).unwrap(), &draft, false).unwrap();
    assert!(save(&path, load(&path).unwrap(), &draft, false).is_err());
    assert_eq!(load(&path).unwrap(), saved);
}
