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
fn import_is_explicit_and_a_checkout_cannot_replace_saved_commands() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = &actions::root(dir.path().to_str().unwrap())?;
    let mut db = connect(dir.path())?;
    migrate(&mut db)?;
    let file = dir.path().join("t3.json");
    let body = r#"{
        // Team scripts
        "scripts": [
            {"name":" Test ", "command":" bun test ", "icon":"test", "stopOnSettle":true,},
            {"name":"Dev", "command":"echo \"/* literal */ // ,]\"",
             "runOnWorktreeCreate":true, "async":false, "runOnSettle":true,
             "previewUrl":"http://localhost:5173", "autoOpenPreview":true},
        ], /* trailing commas */
    }"#;
    fs::write(&file, format!("\u{feff}{body}"))?;
    let view = actions::list(&db, project)?;
    assert!(view["error"].is_null(), "{view}");
    assert_eq!(view["actions"], json!([]));
    assert_eq!(view["imports"][0]["name"], "Test");
    assert_eq!(view["imports"][0]["command"], "bun test");
    assert_eq!(view["imports"][0]["stopOnSettle"], true);
    assert_eq!(view["imports"][1]["icon"], "play");
    assert_eq!(view["imports"][1]["async"], false);
    assert_eq!(view["imports"][1]["autoOpenPreview"], true);
    assert_eq!(
        view["imports"][1]["command"],
        "echo \"/* literal */ // ,]\""
    );
    assert_eq!(jobs::next(&db)?, None);
    let mut step = actions::Step {
        key: "Test".into(),
        name: "Test".into(),
        command: "bun test".into(),
        gate: false,
    };
    assert!(actions::checked(&db, project, &step).is_err());
    actions::save(
        &db,
        project,
        None,
        serde_json::from_value(view["imports"][0].clone())?,
    )?;
    let saved = actions::list(&db, project)?;
    step.key = field(&saved["actions"][0], "key")?.to_string();
    assert_eq!(saved["imports"].as_array().unwrap().len(), 1);
    fs::write(&file, body.replace("bun test", "exit 19"))?;
    assert_eq!(
        actions::list(&db, project)?["imports"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    actions::checked(&db, project, &step)?;
    let mut changed = step.clone();
    changed.command = "exit 19".into();
    assert!(actions::checked(&db, project, &changed).is_err());
    let mut job = json!({"name":"Checks","plan":{"steps":[step],"stopOnError":true},"interval":60});
    assert!(jobs::save(&db, project, "t", &job, 100).is_err());
    job["allowSchedule"] = json!(true);
    jobs::save(&db, project, "t", &job, 100)?;
    assert_eq!(jobs::next(&db)?, Some(160));
    let key = snapshot(&db, project)?["jobs"][0]["id"].clone();
    jobs::set_enabled(&db, project, &json!({"id":key,"enabled":false}), 120)?;
    assert_eq!(jobs::next(&db)?, None);
    let resume = json!({"id":key,"enabled":true});
    jobs::set_enabled(&db, project, &resume, 180)?;
    assert_eq!(jobs::next(&db)?, Some(240));
    let edit = serde_json::from_value(json!({"name":"Test","command":"bun run check"}))?;
    actions::save(&db, project, Some(&step.key), edit)?;
    assert_eq!(jobs::next(&db)?, None);
    assert!(jobs::set_enabled(&db, project, &resume, 200).is_err());
    assert!(actions::checked(&db, project, &step).is_err());
    Ok(())
}

#[test]
fn invalid_project_scripts_are_ignored_as_a_group() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = &actions::root(dir.path().to_str().unwrap())?;
    let mut db = Connection::open_in_memory()?;
    migrate(&mut db)?;
    let valid = json!({"name":"Good","command":"echo hi"});
    for input in [
        r#"{"scripts":[,]}"#.to_string(),
        json!({"scripts":[valid,{"name":"Bad","command":"   "}]}).to_string(),
        json!({"scripts":[valid,{"name":"Bad","command":"hi","icon":"other"}]}).to_string(),
        json!({"scripts":[valid,{"name":"Bad","command":"hi","previewUrl":null}]}).to_string(),
        json!({"scripts":vec![valid.clone();51]}).to_string(),
    ] {
        fs::write(dir.path().join("t3.json"), input)?;
        let view = actions::list(&db, project)?;
        assert!(view["error"].is_string(), "{view}");
        assert_eq!(view["imports"], json!([]));
    }
    Ok(())
}

#[test]
fn legacy_executable_plans_are_archived_without_replay() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(
        "
        CREATE TABLE local_actions(project TEXT,name TEXT,body TEXT);
        CREATE TABLE grants(token TEXT);
        CREATE TABLE jobs(next INTEGER);
        INSERT INTO jobs VALUES (1);
        PRAGMA user_version=1;
    ",
    )?;
    migrate(&mut db)?;
    migrate(&mut db)?;
    assert_eq!(jobs::next(&db)?, None);
    let count: i64 = db.query_row(
        "SELECT count(*) FROM archived_jobs WHERE next IS NULL",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 1);
    assert!(db.prepare("SELECT * FROM grants").is_err());
    Ok(())
}
