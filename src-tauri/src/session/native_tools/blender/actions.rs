//! Resolve all targets, epochs and media against the caller's live session.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    name: Option<String>,
    angle: Option<String>,
    frame: Option<i32>,
    #[serde(default)]
    pub(super) params: serde_json::Map<String, Value>,
}

pub(super) fn writable(call: &Call) -> R<()> {
    if call
        .policy
        .as_ref()
        .is_some_and(|p| p["type"] != "workspaceWrite")
    {
        return Err("Only Studio inspection is available under this policy.".into());
    }
    Ok(())
}

pub(super) fn batch(scene: &Value, items: Vec<Action>) -> R<(Value, String)> {
    if !(1..=64).contains(&items.len()) {
        return Err("Use 1 to 64 edits per batch.".into());
    }
    let mut cmd = command(scene, "batch", None)?;
    let mut edits = Vec::with_capacity(items.len());
    let mut descriptions = vec![];
    for item in items {
        if !matches!(item, Action::Edit { .. } | Action::Create { .. }) {
            return Err("Batch items must be edit or create actions.".into());
        }
        let (edit, description) = mutation(scene, item)?;
        edits.push(edit);
        descriptions.push(description);
    }
    cmd["items"] = Value::Array(edits);
    Ok((cmd, descriptions.join(" · ")))
}

fn check_png(png: &str) -> R<()> {
    if !png.starts_with("iVBORw0KGgo") || png.len() > 32 * 1024 * 1024 {
        return Err("Invalid Studio preview.".into());
    }
    Ok(())
}

pub(super) fn image(mut data: Value) -> R<Value> {
    let Some(obj) = data.as_object_mut() else {
        return Ok(data);
    };
    obj.remove("actor");
    let bytes = obj.remove("png").or_else(|| obj.remove("image"));
    if let Some(Value::String(png)) = bytes {
        check_png(&png)?;
        data["_studioPng"] = Value::String(png);
    }
    Ok(data)
}

// Exclude brush overlays and evaluation masks from the text budget.
pub(super) fn study(data: Value, tool: &Tool) -> R<Value> {
    let mut data = image(data)?;
    let mut images = vec![];
    if matches!(tool, Tool::Evaluation) {
        let mut labels = vec![];
        for view in data
            .get_mut("views")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            for phase in ["original", "candidate"] {
                if let Some(Value::String(png)) = view.remove(phase) {
                    check_png(&png)?;
                    let angle = view
                        .get("angle")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    labels.push(format!("{angle} {phase}"));
                    images.push(Value::String(png));
                }
            }
        }
        if !labels.is_empty() {
            data["images"] = json!(labels);
        }
    }
    if let Some(overlay) = data
        .as_object_mut()
        .and_then(|obj| obj.remove("_studioPng"))
    {
        images.push(overlay);
    }
    if data.to_string().len() > 64 * 1024 {
        return Err("Inspection is too large. Choose a smaller target.".into());
    }
    if !images.is_empty() {
        data["_studioPng"] = Value::Array(images);
    }
    Ok(data)
}

pub(super) async fn apply(
    call: &Call,
    mut cmd: Value,
    description: String,
    feedback: Option<Value>,
) -> R<Value> {
    if let Some(options) = feedback {
        cmd["feedback"] = options;
    }
    let name = cmd["name"].as_str().unwrap_or_default().to_owned();
    let mut updated = send(call, cmd).await?;
    // The write has succeeded even if the refreshed catalog is unavailable.
    let mut data = inspect(&updated, &call.thread, &name, false, false, 0)
        .unwrap_or_else(|error| json!({"inspectionError":error}));
    let mut feedback = updated["feedback"].take();
    let mut images = vec![];
    let mut labels = vec![];
    for phase in ["before", "after"] {
        if let Some(png) = feedback[phase].as_str() {
            if let Err(error) = check_png(png) {
                feedback[phase] = Value::Null;
                if feedback["previewError"].is_null() {
                    feedback["previewError"] = json!(format!("{phase}: {error}"));
                }
                continue;
            }
            images.push(feedback[phase].take());
            labels.push(phase);
        }
    }
    if feedback["published"] == false {
        data["executedOnCopy"] = json!(description);
    } else {
        data["applied"] = json!(description);
    }
    data["images"] = json!(labels);
    data["_studioPng"] = Value::Array(images);
    data["feedback"] = feedback;
    Ok(data)
}

async fn memory(call: &Call, mut cmd: Value) -> R<Value> {
    let project = crate::session::studio_task(&call.thread, None).await?;
    let params = cmd["params"].take();
    let action = match params["action"].as_str().unwrap_or("list") {
        "list" => "designs",
        "show" => "design",
        "save" => "saveDesign",
        _ => return Err("Use list, show or save for project designs.".into()),
    };
    for key in [
        "id",
        "query",
        "checkpoint",
        "label",
        "note",
        "decision",
        "status",
        "revision",
        "userDecision",
    ] {
        if let Some(value) = params.get(key) {
            cmd[key] = value.clone();
        }
    }
    if action == "saveDesign" {
        writable(call)?;
        let mut view = cmd.clone();
        view["op"] = json!("view");
        view["params"] = params.get("view").cloned().unwrap_or_else(|| json!({}));
        cmd["png"] = send(call, view).await?["image"].take();
        cmd["agent"] = json!(true);
    }
    image(crate::studio::visuals::designs(project, &call.thread, action, cmd).await?)
}

pub(super) async fn execute(
    call: &Call,
    scene: &Value,
    op: &str,
    req: Request,
    feedback: Option<Value>,
) -> R<Value> {
    let mut cmd = command(scene, op, req.name.as_deref())?;
    cmd["snapshot"] = scene["snapshot"].clone();
    cmd["params"] = Value::Object(req.params);
    if let Some(angle) = req.angle {
        cmd["angle"] = json!(angle);
    }
    if let Some(frame) = req.frame {
        check_frame(scene, frame)?;
        cmd["frame"] = json!(frame);
    }
    let action = cmd["params"]["action"].as_str().unwrap_or_default();
    match (op, action) {
        ("memory", _) => return memory(call, cmd).await,
        ("python", _) | ("checkpoint", "restore") | ("lock", "acquire") => {
            writable(call)?;
            cmd["epoch"] = json!(key(&scene["collab"], "epoch")?);
        }
        ("checkpoint", "save") => {
            writable(call)?;
            let params = &mut cmd["params"];
            if params["name"].is_null() && params["label"].is_null() && params["query"].is_string()
            {
                params["name"] = params["query"].clone();
            }
        }
        ("godot", action) if !matches!(action, "" | "status" | "inspect") => writable(call)?,
        ("reference", "extract") => writable(call)?,
        _ => (),
    }
    if op == "python" {
        if !cmd["params"]["code"].is_string() {
            return Err("Provide Blender Python in params.code. Assign result for structured output and call studio_update() for intermediate live views.".into());
        }
        return apply(call, cmd, "Blender Python".into(), feedback).await;
    }
    image(send(call, cmd).await?)
}
