//! Project-scoped visual decisions and previews of complete Blender checkpoints.
use super::*;
use sha2::{Digest, Sha256};

static LIBRARY: Mutex<()> = Mutex::new(());

fn read_png(file: &Path) -> Result<String> {
    ensure!(
        file.metadata()?.len() <= 22 * 1024 * 1024,
        "Preview exceeds 22 MiB."
    );
    Ok(STANDARD.encode(fs::read(file)?))
}

pub(crate) async fn designs(
    project: String,
    thread: &str,
    action: &str,
    payload: Value,
) -> Result<Value, String> {
    let (thread, action) = (thread.to_owned(), action.to_owned());
    tokio::task::spawn_blocking(move || -> Result<Value> {
        let link = ACTIVE.lock().unwrap().clone().context("Studio disconnected.")?;
        let header = link.preflight(&payload)?;
        ensure!(payload["session"] == link.id && link.admits(&thread), "Studio access ended.");
        let scope = if project.starts_with("scratch/") { format!("scratch/{}",link.owner) } else {project};
        let root = APP.get().context("Studio not initialized.")?.path().app_data_dir()?
            .join("studio").join("designs").join(format!("{:x}", Sha256::digest(scope)));
        let _guard = LIBRARY.lock().unwrap();
        fs::create_dir_all(&root)?;
        let catalog = root.join("catalog.json");
        let mut doc = if catalog.exists(){read_json(&catalog)?}else{json!({"items":[]})};
        let items = doc["items"].as_array_mut().context("Unreadable design library.")?;
        if action=="designs" { return Ok(doc); }
        if action=="saveDesign" {
            let agent = payload["agent"] == true;
            ensure!(link.owner==thread || agent, "Only the owner can add designs here.");
            let label = payload["label"].as_str().unwrap_or("Design").trim();
            let note = payload["note"].as_str().unwrap_or_default().trim();
            ensure!(!label.is_empty() && label.len()<=512 && note.len()<=8000, "Use a short label and decision note.");
            let id = Uuid::new_v4();
            let png=STANDARD.decode(payload["png"].as_str().context("Capture or import a PNG first.")?)?;
            ensure!(png.len()<=22*1024*1024 && png.starts_with(b"\x89PNG\r\n\x1a\n"),"Expected a PNG up to 22 MiB.");
            let requested = payload["status"].as_str().unwrap_or("candidate");
            let status = if agent && (link.owner!=thread || payload["userDecision"]!=true || note.is_empty()){
                "candidate"
            }else{requested};
            ensure!(matches!(status,"candidate"|"approved"|"rejected"), "Choose candidate, approved or rejected.");
            let item = json!({"id":id,"label":label,"note":note,"status":status,
                "recordedBy":if agent {"agent"} else {"owner"},"file":header["file"],"scene":header["scene"],
                "frame":payload["frame"].as_i64().or(header["frame"].as_i64()),
                "created":SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()});
            let image=root.join(format!("{id}.png"));
            fs::write(&image,png)?;
            items.insert(0,item.clone());
            if let Err(error)=memory::persist(&catalog,doc) {
                let _=fs::remove_file(image);
                return Err(error);
            }
            return Ok(item);
        }
        let id:Uuid=serde_json::from_value(payload["id"].clone())?;
        let pos=items.iter().position(|d|d["id"]==json!(id)).context("Design unavailable.")?;
        let image=root.join(format!("{id}.png"));
        if action=="design" {
            let mut result=items[pos].clone();
            result["png"]=json!(read_png(&image)?);
            return Ok(result);
        }
        ensure!(link.owner==thread,"Only the owner can change design decisions.");
        match action.as_str(){
            "setDesign"=>{
                ensure!(matches!(payload["status"].as_str(),Some("approved"|"rejected"|"candidate")), "Unknown decision.");
                items[pos]["status"]=payload["status"].clone();
                items[pos]["recordedBy"]=json!("owner");
                if let Some(note)=payload["note"].as_str(){items[pos]["note"]=json!(note);}
            },
            "deleteDesign"=> {items.remove(pos);},
            _=>bail!("Unknown design action.")
        }
        let result=memory::persist(&catalog,doc)?;
        if action=="deleteDesign" {fs::remove_file(image)?;}
        Ok(result)
    }).await.map_err(|e|e.to_string())?.map_err(|e|format!("{e:#}"))
}

// Keep the image in the existing version manifest. It then follows the exact
// lifetime of its .blend, including automatic rotation, without a second index.
pub(super) fn attach_preview(path: &Path, image: &Path) -> Result<()> {
    let path = path.with_file_name("version.json");
    let mut doc = read_json(&path)?;
    doc["preview"] = json!(read_png(image)?);
    memory::persist(&path, doc)?;
    Ok(())
}

fn version_path(owner: &str, id: Uuid) -> Result<PathBuf> {
    #[cfg(not(test))]
    let root = APP
        .get()
        .context("Studio not initialized.")?
        .state::<crate::Desktop>()
        .dir
        .clone();
    #[cfg(test)]
    let root = checkpoints::TEST_ROOT
        .lock()
        .unwrap()
        .clone()
        .context("No fixture storage.")?;
    ensure!(
        owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "Invalid task."
    );
    Ok(root
        .join("studio")
        .join("checkpoints")
        .join(owner)
        .join(id.to_string()))
}

pub(super) fn checkpoint(link: &Link, payload: &Value, actor: &str) -> Result<Value> {
    let params = &payload["params"];
    let action = params["action"].as_str().unwrap_or("list");
    ensure!(
        link.owner == actor,
        "Checkpoints belong to the Studio owner."
    );
    link.preflight(payload)?;
    if action == "list" {
        return Ok(json!({"versions":checkpoints::versions(actor)?}));
    }
    if action == "save" {
        let mut data = link.checkpoint(
            payload,
            params["name"].as_str().unwrap_or("Studio checkpoint"),
            false,
            None,
        )?;
        let id: Uuid = serde_json::from_value(data["id"].clone())?;
        data["png"] = read_json(&version_path(actor, id)?.join("version.json"))?["preview"].take();
        return Ok(data);
    }
    let id: Uuid = serde_json::from_value(params["version"].clone())?;
    let dir = version_path(actor, id)?;
    let mut data = read_json(&dir.join("version.json"))?;
    ensure!(
        data["id"] == json!(id) && data["bytes"] == dir.join("scene.blend").metadata()?.len(),
        "Incomplete checkpoint."
    );
    if action == "show" {
        data["png"] = data["preview"].take();
        return Ok(data);
    }
    ensure!(action == "restore", "Use list, show, save or restore.");
    ensure!(
        link.preflight(payload)?["headless"] == true,
        "Use a headless session for instant restore."
    );
    ensure!(
        data["parent"] == json!(link.parent),
        "Use Branch to open a checkpoint from a different branch."
    );
    let mut command = payload.clone();
    command["op"] = json!("rollback");
    command["restorePath"] = json!(dir.join("scene.blend"));
    command["sourceFile"] = data["file"].clone();
    link.command(command, Some(actor))?;
    data["restored"] = json!(true);
    data["png"] = data["preview"].take();
    Ok(data)
}
