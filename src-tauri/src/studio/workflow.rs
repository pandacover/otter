use super::*;

// A workflow may keep running while the Studio panel is closed. Validate the
// owner-approved scope both at admission and after slow native thread setup.
pub(crate) fn verify(actor: &str, scope: &Value) -> Result<(), String> {
    let link = ACTIVE
        .lock()
        .unwrap()
        .clone()
        .ok_or("Blender disconnected.")?;
    link.check(
        scope["owner"].as_str().unwrap_or_default(),
        scope["session"].as_str().unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    link.preflight(scope).map_err(|e| e.to_string())?;
    let state = link.collab.lock().unwrap();
    if !state.admits(actor)
        || state.describe()["epoch"] != scope["epoch"]
        || link.path("stop").exists()
    {
        return Err("Studio sharing changed. Review the workflow before continuing.".into());
    }
    Ok(())
}
