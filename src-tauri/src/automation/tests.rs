use super::*;
use std::fs;

#[test]
fn guidance_is_opt_in_project_scoped_and_removable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = connect(dir.path())?;
    migrate(&mut db)?;
    assert_eq!(guide(&db, "p")?, (String::new(), false));
    save_guidance(&db, "p", "Use fixtures", true)?;
    assert_eq!(guide(&db, "other")?, (String::new(), false));
    drop(db);
    let db = connect(dir.path())?;
    assert_eq!(guide(&db, "p")?, ("Use fixtures".into(), true));
    save_guidance(&db, "p", "Use fixtures", false)?;
    assert_eq!(guide(&db, "p")?, ("Use fixtures".into(), false));
    assert!(save_guidance(&db, "p", &"x".repeat(16385), true).is_err());
    save_guidance(&db, "p", "", false)?;
    assert_eq!(guide(&db, "p")?, (String::new(), false));
    Ok(())
}

#[test]
fn repo_script_review_is_scoped_and_expires_on_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = &actions::root(dir.path().to_str().unwrap())?;
    let mut db = connect(dir.path())?;
    migrate(&mut db)?;
    fs::create_dir(dir.path().join(".zero"))?;
    let defs = dir.path().join(".zero/actions.json");
    let script = dir.path().join("check.js");
    fs::write(&script, "original")?;
    let body = r#"[{"name":"Test","exe":"whoami.exe","args":["check.js"]}]"#;
    fs::write(&defs, body)?;
    let (mut list, errors) = actions::list(&db, project)?;
    assert!(errors.is_empty(), "{errors:?}");
    let action = list.remove(0);
    assert!(action.grant.is_none());
    actions::trust(&db, project, &action.key, &action.revision)?;
    let alias = actions::root(dir.path().join(".zero/..").to_str().unwrap())?;
    assert_eq!(project, &alias);
    let grant = actions::list(&db, &alias)?.0.remove(0).grant.unwrap();
    let step = actions::Step {
        key: action.key,
        revision: action.revision,
        grant,
        gate: true,
    };
    actions::checked(&db, project, &step)?;
    let mut job =
        json!({"name":"Checks","plan":{"steps":[step],"stopOnError":true},"interval":300});
    assert!(jobs::save(&db, project, "t", &job, 100).is_err());
    job["allowSchedule"] = json!(true);
    jobs::save(&db, project, "t", &job, 100)?;
    assert_eq!(jobs::next(&db)?, Some(400));
    fs::write(&script, "modified")?;
    assert!(actions::checked(&db, project, &step).is_err());
    assert!(actions::trust(&db, project, &step.key, &step.revision).is_err());
    fs::write(&script, "original")?;
    assert!(actions::checked(&db, project, &step).is_err());
    fs::write(&defs, format!("{body}\n"))?;
    assert!(actions::checked(&db, project, &step).is_err());
    fs::write(&defs, body)?;
    actions::trust(&db, project, &step.key, &step.revision)?;
    assert!(actions::checked(&db, project, &step).is_err());
    Ok(())
}

#[test]
fn rejects_escape_and_binds_local_binary() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = &actions::root(dir.path().to_str().unwrap())?;
    let mut db = connect(dir.path())?;
    migrate(&mut db)?;
    let exe = dir.path().join("example.exe");
    fs::write(&exe, b"fake binary never executed")?;
    let mut def: actions::Definition =
        serde_json::from_value(json!({"name":"Check","exe":exe,"folder":".."}))?;
    assert!(actions::save(&db, project, def.clone()).is_err());
    def.folder.clear();
    actions::save(&db, project, def)?;
    let a = actions::list(&db, project)?.0.remove(0);
    fs::write(&exe, b"changed")?;
    assert!(actions::trust(&db, project, &a.key, &a.revision).is_err());
    Ok(())
}
