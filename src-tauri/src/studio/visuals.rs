//! Project decisions and reference images. The editable scenes they point at
//! belong to the task checkpoint store.
use super::*;
use std::collections::HashMap;

static LIBRARY: Mutex<()> = Mutex::new(());

fn read_png(file: &Path) -> Result<String> {
    ensure!(
        file.metadata()?.len() <= 22 * 1024 * 1024,
        "Preview exceeds 22 MiB."
    );
    Ok(STANDARD.encode(fs::read(file)?))
}

fn catalog(path: &Path) -> Result<Value> {
    let doc = if path.try_exists()? {
        read_json(path)?
    } else {
        json!({"items":[]})
    };
    ensure!(doc["items"].is_array(), "Unreadable design library.");
    Ok(doc)
}

// Catalog replacement is atomic. Reads never wait for another Blender save.
// Keep the newest decision for each scene within the owning task only.
pub(super) fn decisions(owner: &str, scope: &str) -> Result<HashMap<Uuid, Value>> {
    ensure!(
        scope.len() == 64 && scope.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid design library."
    );
    let path = memory::studio_dir()?
        .join("designs")
        .join(scope)
        .join("catalog.json");
    let mut doc = catalog(&path)?;
    let mut decisions = HashMap::new();
    for row in doc["items"].as_array_mut().unwrap() {
        if row["checkpointOwner"] == owner {
            if let Some(id) = row["checkpoint"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                decisions.entry(id).or_insert_with(|| row.take());
            }
        }
    }
    Ok(decisions)
}

pub(super) fn query(params: &Value) -> Option<String> {
    ["query", "note", "label"]
        .into_iter()
        .filter_map(|key| params[key].as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
        .map(str::to_lowercase)
}

// Search the same vocabulary in both galleries. A request such as "approved
// amber cloak" can span a decision, a label and a note. Ties stay newest first.
pub(super) fn search(rows: &mut Vec<Value>, query: &str) {
    let mut matches = Vec::new();
    for row in rows.drain(..) {
        let fields = [
            "id",
            "checkpoint",
            "name",
            "label",
            "status",
            "note",
            "change",
            "scene",
            "file",
        ]
        .map(|key| row[key].as_str().unwrap_or_default().to_lowercase());
        if query.split_whitespace().all(|word| match word {
            // A note can mention a previous vote. Prefer the current decision.
            "approved" | "rejected" | "candidate" if row["status"].is_string() => {
                row["status"] == word
            }
            _ => fields.iter().any(|f| f.contains(word)),
        }) {
            let rank = (
                fields.iter().any(|field| field == query),
                row["status"] == "approved",
                row["status"] != "rejected",
                fields.iter().any(|field| field.contains(query)),
            );
            matches.push((rank, row));
        }
    }
    matches.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    rows.extend(matches.into_iter().map(|(_, row)| row));
}

pub(crate) async fn designs(
    project: String,
    thread: &str,
    action: &str,
    mut payload: Value,
) -> Result<Value, String> {
    memory::prepare_design(thread, action, &mut payload).map_err(|e| e.to_string())?;
    let (thread, action) = (thread.to_owned(), action.to_owned());
    tokio::task::spawn_blocking(move || access(&project, &thread, &action, &payload))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn access(project: &str, thread: &str, action: &str, payload: &Value) -> Result<Value> {
    let link = ACTIVE
        .lock()
        .unwrap()
        .clone()
        .context("Studio disconnected.")?;
    let header = link.preflight(payload)?;
    ensure!(
        payload["session"] == link.id && link.admits(thread),
        "Studio access ended."
    );
    let scope = memory::scope(project, &link.owner);
    let root = memory::studio_dir()?.join("designs").join(&scope);
    if action == "saveDesign" {
        return save_design(&link, thread, &header, payload, &root, &scope);
    }

    let _guard = LIBRARY.lock().unwrap();
    let path = root.join("catalog.json");
    let mut doc = catalog(&path)?;
    let items = doc["items"].as_array_mut().unwrap();
    let pos = if action == "designs" || (action == "design" && payload["id"].is_null()) {
        if let Some(query) = query(payload) {
            search(items, &query);
        } else {
            ensure!(action == "designs", "Choose a design ID or search query.");
        }
        if action == "designs" {
            return Ok(doc);
        }
        ensure!(!items.is_empty(), "No matching design.");
        0
    } else {
        items
            .iter()
            .position(|d| d["id"] == payload["id"])
            .context("Design unavailable.")?
    };
    let id: Uuid = serde_json::from_value(items[pos]["id"].clone())?;
    let image = root.join(format!("{id}.png"));
    if action == "design" {
        let mut result = items[pos].clone();
        result["png"] = json!(read_png(&image)?);
        return Ok(result);
    }
    ensure!(
        link.owner == thread,
        "Only the owner can change design decisions."
    );
    match action {
        "setDesign" => {
            ensure!(
                matches!(
                    payload["status"].as_str(),
                    Some("approved" | "rejected" | "candidate")
                ),
                "Unknown decision."
            );
            items[pos]["status"] = payload["status"].clone();
            items[pos]["recordedBy"] = json!("owner");
            if let Some(note) = payload["note"].as_str() {
                items[pos]["note"] = json!(note);
            }
        }
        "deleteDesign" => {
            items.remove(pos);
        }
        _ => bail!("Unknown design action."),
    }
    let result = memory::persist(&path, doc)?;
    if action == "deleteDesign" {
        fs::remove_file(image)?;
    }
    Ok(result)
}

fn save_design(
    link: &Link,
    thread: &str,
    header: &Value,
    payload: &Value,
    root: &Path,
    scope: &str,
) -> Result<Value> {
    let agent = payload["agent"] == true;
    let owner = link.owner == thread;
    ensure!(owner || agent, "Only the owner can add designs here.");
    let label = payload["label"].as_str().unwrap_or("Design").trim();
    let note = payload["note"].as_str().unwrap_or_default().trim();
    ensure!(
        !label.is_empty() && label.len() <= 512,
        "Use a short design label."
    );
    let mut png = STANDARD.decode(
        payload["png"]
            .as_str()
            .context("Capture or import a PNG first.")?,
    )?;
    ensure!(
        png.len() <= 22 * 1024 * 1024 && png.starts_with(b"\x89PNG\r\n\x1a\n"),
        "Expected a PNG up to 22 MiB."
    );
    let status = if agent && (!owner || payload["userDecision"] != true || note.is_empty()) {
        "candidate"
    } else {
        payload["status"].as_str().unwrap_or("candidate")
    };
    ensure!(
        matches!(status, "candidate" | "approved" | "rejected"),
        "Choose candidate, approved or rejected."
    );

    // Imported references and guest suggestions can remain image-only. A
    // capture by the owner gets a complete named save unless it identifies
    // an existing version. Never hold the catalog lock during a Blender call.
    let checkpoint = if !owner || payload["checkpoint"] == false {
        None
    } else if let Some(id) = payload["checkpoint"].as_str() {
        Some(Uuid::parse_str(id)?)
    } else {
        let _permit = link.queue.blocking_lock();
        let current = link.preflight(payload)?;
        ensure!(
            payload["snapshot"].is_null() || current["snapshot"] == payload["snapshot"],
            "The scene changed. Capture this design again."
        );
        let name: String = label
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        let saved = link.checkpoint(&current, &name, false, None)?;
        Some(serde_json::from_value(saved["id"].clone())?)
    };

    let _guard = LIBRARY.lock().unwrap();
    let path = root.join("catalog.json");
    let mut doc = catalog(&path)?;
    let id = Uuid::new_v4();
    let mut item = json!({
        "id":id, "label":label, "note":note, "status":status,
        "recordedBy":if agent {"agent"} else {"owner"},
        "file":header["file"], "scene":header["scene"],
        "frame":payload["frame"].as_i64().or(header["frame"].as_i64()),
        "created":SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()
    });
    if let Some(version) = checkpoint {
        // Native memory.save normally supplies a fresh view. When the user
        // picked an older version, use that scene's image instead.
        let historical = agent && payload["checkpoint"].is_string();
        let source = checkpoints::link_design(thread, version, scope, historical)?;
        if let Some(preview) = source["png"].as_str() {
            png = STANDARD.decode(preview)?;
        }
        item["checkpoint"] = json!(version);
        item["checkpointOwner"] = json!(thread);
        item["file"] = source["file"].clone();
        item["scene"] = source["scene"].clone();
        if historical || payload["frame"].is_null() {
            item["frame"] = source["frame"].clone();
        }
    }
    fs::create_dir_all(root)?;
    let image = root.join(format!("{id}.png"));
    fs::write(&image, png)?;
    doc["items"].as_array_mut().unwrap().insert(0, item.clone());
    if let Err(error) = memory::persist(&path, doc) {
        let _ = fs::remove_file(image);
        if let Some(version) = checkpoint {
            return Err(error).context(format!(
                "The scene was saved as {version}, but its design was not recorded."
            ));
        }
        return Err(error);
    }
    Ok(item)
}

pub(super) fn checkpoint(link: &Link, payload: &Value, actor: &str) -> Result<Value> {
    checkpoints::agent(link, payload, actor)
}
