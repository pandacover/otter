//! A project library contains instructions only. Task identities, grants,
//! dispatch requests and results never cross the template boundary.
use super::*;
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    role: String,
    brief: String,
    after: Vec<usize>,
    hold: bool,
}

fn validate(value: &Value) -> Result<()> {
    let items: Vec<Recipe> = serde_json::from_value(value.clone())?;
    ensure!(items.len() <= 32, "Keep up to 32 templates per project.");
    let mut names = HashSet::new();
    for item in items {
        let name = item.name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 80 && names.insert(name.to_lowercase()),
            "Choose a unique template name (up to 80 characters)."
        );
        ensure!((1..=8).contains(&item.steps.len()), "Use 1–8 steps.");
        for (i, step) in item.steps.iter().enumerate() {
            ensure!(
                !step.role.trim().is_empty()
                    && step.role.len() <= 100
                    && !step.brief.trim().is_empty()
                    && step.brief.chars().count() <= 4000,
                "Each step needs a role and a brief of up to 4,000 characters."
            );
            ensure!(
                step.role != "Reviewer" || step.hold,
                "Reviewer handoffs need approval."
            );
            let mut seen = HashSet::new();
            ensure!(
                step.after.iter().all(|&n| n < i && seen.insert(n)),
                "Each prerequisite must be a distinct earlier step."
            );
        }
    }
    Ok(())
}

// Called under the project notes writer lock after owner and scene checks.
pub(super) fn access(path: &Path, action: &str, payload: &Value) -> Result<Value> {
    let mut doc = if path.try_exists()? {
        let doc = read_json(path)?;
        ensure!(doc["revision"].is_string(), "Invalid workflow library.");
        validate(&doc["items"])?;
        doc
    } else {
        json!({"revision":"","items":[]})
    };
    if action == "templates" {
        return Ok(doc);
    }
    ensure!(
        doc["revision"] == payload["revision"],
        "Templates changed. Reopen collaboration before saving."
    );
    validate(&payload["items"])?;
    doc["items"] = payload["items"].clone();
    memory::persist(path, doc)
}

#[test]
fn template_edits_cannot_replay_authority_or_overwrite_newer_plans() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workflows.json");
    let mut input = json!({"revision":"","items":[{"name":"Review","steps":[
        {"brief":"Check the rig","role":"Reviewer","after":[],"hold":true}
    ]}]});
    let saved = access(&path, "saveTemplates", &input).unwrap();
    assert!(access(&path, "saveTemplates", &input).is_err());
    input["revision"] = saved["revision"].clone();
    input["items"][0]["steps"][0]["task"] = json!("old-task");
    assert!(access(&path, "saveTemplates", &input).is_err());
    assert_eq!(access(&path, "templates", &Value::Null).unwrap(), saved);
}
