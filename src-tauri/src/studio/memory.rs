//! Project direction, visual decisions and per-source surface annotations.
//! The session service resolves project scope. PNGs stay in the visual library.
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

fn vector(value: &Value) -> Option<[f64; 3]> {
    let [x, y, z] = value.as_array()?.as_slice() else {
        return None;
    };
    let v = [x.as_f64()?, y.as_f64()?, z.as_f64()?];
    v.iter().all(|n| n.is_finite()).then_some(v)
}

fn valid_capture(pin: &Value) -> bool {
    // Old pins can lack one or both vectors. A saved normal always describes
    // a specific world point at the captured frame.
    let point = vector(&pin["worldAtCapture"]);
    if pin["normalAtCapture"].is_null() {
        return pin["worldAtCapture"].is_null() || point.is_some();
    }
    point.is_some()
        && vector(&pin["normalAtCapture"])
            .is_some_and(|v| (v.iter().map(|n| n * n).sum::<f64>() - 1.0).abs() <= 1e-4)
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
                    && valid_capture(item)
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

// The catalog is atomically replaced by visuals::designs. Read just its
// metadata during the notes preflight, without loading images or touching
// either the pin or direction revision.
fn include_designs(doc: &mut Value, path: &Path) -> Result<()> {
    const LIMIT: usize = 8;
    const STATUSES: [&str; 3] = ["approved", "rejected", "candidate"];
    let catalog = if path.try_exists()? {
        read_json(path)?
    } else {
        json!({"items": [], "revision": ""})
    };
    let items = catalog["items"].as_array().context("Invalid designs.")?;
    let mut counts = [0; 3];
    let mut selected = Vec::new();
    for (index, row) in items.iter().enumerate() {
        let status = STATUSES
            .iter()
            .position(|s| row["status"] == *s)
            .context("Unknown design status.")?;
        // A burst of new drafts must not hide the last approval or rejection.
        if counts[status] == 0 {
            selected.push(index);
        }
        counts[status] += 1;
    }
    for index in 0..items.len().min(LIMIT) {
        if selected.len() == LIMIT {
            break;
        }
        if !selected.contains(&index) {
            selected.push(index);
        }
    }
    selected.sort_unstable();
    let mut designs = Vec::with_capacity(selected.len());
    for index in selected {
        let row = &items[index];
        let clip = |key: &str, limit| {
            row[key]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(limit)
                .collect::<String>()
        };
        designs.push(json!({
            "id":clip("id", 36), "status":row["status"], "recordedBy":clip("recordedBy", 12),
            "label":clip("label", 160), "note":clip("note", 480),
            "checkpoint":row["checkpoint"].as_str(), "checkpointOwner":row["checkpointOwner"].as_str(),
            "scene":clip("scene", 160), "file":clip("file", 256),
            "frame":row["frame"].as_i64(), "created":row["created"].as_u64()
        }));
    }
    doc["designs"] = Value::Array(designs);
    doc["designCounts"] = json!({
        "approved":counts[0], "rejected":counts[1], "candidate":counts[2]
    });
    doc["designRevision"] = json!(catalog["revision"].as_str().unwrap_or_default());
    Ok(())
}

pub(super) fn scope(project: &str, owner: &str) -> String {
    let key = if project.starts_with("scratch/") {
        format!("scratch/{owner}")
    } else {
        project.to_owned()
    };
    format!("{:x}", Sha256::digest(key))
}

pub(super) fn studio_dir() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = checkpoints::TEST_ROOT.lock().unwrap().as_ref() {
        return Ok(dir.join("studio"));
    }
    Ok(APP
        .get()
        .context("Studio not initialized.")?
        .path()
        .app_data_dir()?
        .join("studio"))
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
    let scope = scope(project, &link.owner);
    let studio = studio_dir()?;
    let dir = studio.join("notes").join(&scope);
    let key = json!([header["source"], header["scene"], header["file"]]);
    let pin_path = dir.join(format!("{:x}.json", Sha256::digest(key.to_string())));
    let _guard = WRITER.lock().unwrap();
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
    if action == "memory" {
        let catalog = studio.join("designs").join(scope).join("catalog.json");
        if include_designs(&mut doc, &catalog).is_err() {
            // A damaged catalog must not make unrelated direction or pins unusable.
            doc["designsUnavailable"] = json!(true);
        }
    }
    Ok(doc)
}

pub(super) fn prepare_design(thread: &str, action: &str, payload: &mut Value) -> Result<()> {
    ensure!(payload.is_object(), "Missing design request.");
    // Native requests carry op=memory. Only desktop commands carry a matching
    // threadId without an op. Default to agent provenance on ambiguous writes.
    let agent =
        payload["agent"] == true || !payload["op"].is_null() || payload["threadId"] != thread;
    ensure!(
        !agent || !matches!(action, "setDesign" | "deleteDesign"),
        "Agents can record a new design but cannot change or delete a saved decision."
    );
    if action == "saveDesign" {
        payload["agent"] = json!(agent);
        let png = payload["png"]
            .as_str()
            .context("Capture or import a PNG first.")?;
        ensure!(
            png.len() <= (22usize * 1024 * 1024).div_ceil(3) * 4,
            "Expected a PNG up to 22 MiB."
        );
    }
    if matches!(action, "saveDesign" | "setDesign") {
        ensure!(
            payload["note"].as_str().unwrap_or_default().len() <= 8000,
            "Use a shorter design note."
        );
    }
    Ok(())
}

pub(crate) async fn call(
    project: String,
    thread: &str,
    action: &str,
    payload: Value,
) -> Result<Value, String> {
    if matches!(
        action,
        "designs" | "design" | "saveDesign" | "setDesign" | "deleteDesign"
    ) {
        // One catalog, writer lock and decision policy for both dispatchers.
        // visuals enforces owner + explicit userDecision + note for agent decisions.
        return visuals::designs(project, thread, action, payload).await;
    }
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

#[test]
fn surface_capture_round_trips_and_invalid_normals_preserve_old_notes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pins.json");
    let old = json!({"text":"Seam","name":"Coat","frame":3,"face":[1,2,3],"weights":[0.5,0.5,0]});
    let mut pin = old.clone();
    pin["worldAtCapture"] = json!([0.125, -3.25, 8]);
    pin["normalAtCapture"] = json!([0.0, -0.6, 0.8]);
    let mut input = json!({"revision":"","pins":[old,pin]});
    let saved = save(&path, load(&path).unwrap(), &input, true).unwrap();
    assert_eq!(saved["pins"], input["pins"]);
    input["revision"] = saved["revision"].clone();
    for bad in [json!([1, 0]), json!([0, 0, 0]), json!([0, 3, 4])] {
        input["pins"][1]["normalAtCapture"] = bad;
        assert!(save(&path, saved.clone(), &input, true).is_err());
    }
    assert_eq!(load(&path).unwrap(), saved);
}

#[test]
fn design_summary_retains_decisions_without_images_or_changes_to_notes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let mut doc = json!({"revision":"notes"});
    include_designs(&mut doc, &path).unwrap();
    assert_eq!(doc["designs"], json!([]));
    let mut items = vec![json!({"status":"candidate","recordedBy":"agent"}); 12];
    for status in ["approved", "rejected"] {
        items.push(
            json!({"status":status, "recordedBy":"owner", "note":"線".repeat(640), "png":"omit"}),
        );
    }
    let catalog = persist(&path, json!({"items":items})).unwrap();
    include_designs(&mut doc, &path).unwrap();
    assert_eq!(doc["revision"], "notes");
    assert_eq!(doc["designRevision"], catalog["revision"]);
    assert_eq!(doc["designCounts"]["candidate"], 12);
    let summaries = doc["designs"].as_array().unwrap();
    assert_eq!(summaries.len(), 8);
    assert_eq!(summaries[0]["recordedBy"], "agent");
    assert_eq!(summaries[6]["status"], "approved");
    assert_eq!(summaries[7]["status"], "rejected");
    assert_eq!(summaries[7]["note"].as_str().unwrap().chars().count(), 480);
    assert!(summaries.iter().all(|s| s.get("png").is_none()));
}

#[test]
fn native_writes_keep_agent_provenance_even_on_the_owner_thread() {
    let mut input = json!({"threadId":"t","op":"memory","agent":false,"status":"approved","png":"iVBORw0KGgo="});
    prepare_design("t", "saveDesign", &mut input).unwrap();
    assert_eq!(input["agent"], true);
    assert!(prepare_design("t", "setDesign", &mut input).is_err());
    assert!(prepare_design("t", "deleteDesign", &mut input).is_err());
    let mut desktop = json!({"threadId":"t","png":"iVBORw0KGgo="});
    prepare_design("t", "saveDesign", &mut desktop).unwrap();
    assert_eq!(desktop["agent"], false);
}
