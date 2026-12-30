//! Resolve all targets, epochs and media against the caller's live session.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    name: Option<String>,
    angle: Option<String>,
    frame: Option<i32>,
    #[serde(default)]
    apply: bool,
    epoch: Option<String>,
    #[serde(default)]
    pub(super) params: serde_json::Map<String, Value>,
}

fn writable(call: &Call) -> R<()> {
    if call
        .policy
        .as_ref()
        .is_some_and(|p| p["type"] != "workspaceWrite")
    {
        return Err("Only Studio inspection is available under this policy.".into());
    }
    Ok(())
}

fn live(scene: &Value, epoch: Option<&str>) -> R<()> {
    if scene["collab"]["live"] != true
        || epoch.is_none()
        || epoch != scene["collab"]["epoch"].as_str()
    {
        return Err("Live edits paused or permissions changed. Stop and inspect again.".into());
    }
    Ok(())
}

pub(super) fn mutation(scene: &Value, action: Action) -> R<(Value, String)> {
    match action {
        Action::Edit {
            name, stamp, edit, ..
        } => edit_command(scene, &name, &stamp, edit),
        Action::Create { .. } => proposal(action, scene),
        _ => Err("Batch items must be edit or create actions.".into()),
    }
}

pub(super) fn batch(scene: &Value, items: Vec<Action>) -> R<(Value, String)> {
    if !(1..=64).contains(&items.len()) {
        return Err("Use 1 to 64 edits per batch.".into());
    }
    let mut cmd = command(scene, "batch", None)?;
    let mut edits = Vec::with_capacity(items.len());
    let mut descriptions = vec![];
    for item in items {
        let (edit, description) = mutation(scene, item)?;
        edits.push(edit);
        descriptions.push(description);
    }
    cmd["items"] = Value::Array(edits);
    Ok((cmd, descriptions.join(" · ")))
}

pub(super) fn image(mut data: Value) -> R<Value> {
    let Some(obj) = data.as_object_mut() else {
        return Ok(data);
    };
    obj.remove("actor");
    let bytes = obj.remove("png").or_else(|| obj.remove("image"));
    if let Some(Value::String(png)) = bytes {
        if !png.starts_with("iVBORw0KGgo") || png.len() > 32 * 1024 * 1024 {
            return Err("Invalid Studio preview.".into());
        }
        data["_studioPng"] = Value::String(png);
    }
    Ok(data)
}

pub(super) async fn apply(
    call: &Call,
    scene: &Value,
    mut cmd: Value,
    description: String,
    apply: bool,
    epoch: Option<&str>,
) -> R<Value> {
    writable(call)?;
    live(scene, epoch)?;
    if !apply {
        return Err("Set apply=true to execute this Live operation.".into());
    }
    cmd["epoch"] = scene["collab"]["epoch"].clone();
    let name = cmd["name"].as_str().unwrap_or_default().to_owned();
    let mut updated = send(call, cmd).await?;
    let mut data = inspect(&updated, &call.thread, &name, false, false, 0)?;
    let mut feedback = updated["feedback"].take();
    let mut images = vec![];
    let mut labels = vec![];
    for phase in ["before", "after"] {
        if feedback[phase].is_string() {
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

pub(super) async fn execute(call: &Call, scene: &Value, op: &str, req: Request) -> R<Value> {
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
    match op {
        "python" => {
            if call.policy.is_some() || scene["owner"] != call.thread {
                return Err("Python requires the full-access Studio owner.".into());
            }
            if !cmd["params"]["code"].is_string() {
                return Err(
                    "Provide Blender Python in params.code. Assign result for structured output."
                        .into(),
                );
            }
            return apply(
                call,
                scene,
                cmd,
                "Blender Python".into(),
                req.apply,
                req.epoch.as_deref(),
            )
            .await;
        }
        "memory" => return memory(call, cmd).await,
        "godot" if !matches!(action, "status" | "inspect") => writable(call)?,
        "reference" if action == "extract" => writable(call)?,
        "checkpoint" if action == "save" => writable(call)?,
        "checkpoint" if action == "restore" => {
            writable(call)?;
            live(scene, req.epoch.as_deref())?;
            if !req.apply {
                return Err("Set apply=true to restore this scene.".into());
            }
            cmd["epoch"] = json!(req.epoch);
        }
        "lock" if action == "acquire" => {
            writable(call)?;
            live(scene, req.epoch.as_deref())?;
            cmd["epoch"] = json!(req.epoch);
        }
        _ => (),
    }
    image(send(call, cmd).await?)
}
