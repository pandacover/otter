use super::*;

fn forget(root: &Path) {
    RECENT.lock().unwrap().retain(|old| old.root != root);
}

fn fixture() -> Result<(tempfile::TempDir, PathBuf, Connection)> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("work");
    fs::create_dir(&repo)?;
    let root = canonical(&repo)?;
    git(&root, &["init", "--initial-branch=main"])?;
    fs::write(root.join("module"), "plain")?;
    fs::write(root.join("other"), "clean")?;
    git(&root, &["add", "module", "other"])?;
    git(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.git/hooks",
            "commit",
            "-m",
            "fixture",
        ],
    )?;
    git(&root, &["update-index", "--assume-unchanged", "module"])?;
    fs::write(root.join("notes"), "untracked")?;
    let mut db = database(dir.path())?;
    let params = json!({"threadId":"one","runId":"setup"});
    capture(&mut db, &root, "before", &params)?;
    capture(&mut db, &root, "after", &params)?;
    forget(&root);
    assert!(has_cached(&db, &root));
    Ok((dir, root, db))
}

#[test]
fn restart_reuses_only_live_clean_files() -> Result<()> {
    let (dir, root, db) = fixture()?;
    drop(db);
    let mut db = database(dir.path())?;
    let prior = take(&db, &root)?;
    assert_eq!(prior.len(), 2);
    assert!(!prior.contains_key("notes"));
    assert_eq!(snapshot(&root, Some(&prior))?.reused, 2);
    let mut unrelated = take(&db, &root)?;
    unrelated.source.as_mut().unwrap().1 = "different-repository".to_string();
    assert_eq!(snapshot(&root, Some(&unrelated))?.reused, 0);

    let path = root.join("module");
    let modified = path.metadata()?.modified()?;
    std::thread::sleep(Duration::from_millis(30));
    fs::write(&path, "drift")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    let mut params = json!({"threadId":"two","runId":"resumed"});
    let result = capture(&mut db, &root, "before", &params)?;
    assert_eq!(result["reused"], 1);
    params["id"] = result["id"].clone();
    let (before, _) = super::super::load(&db, &root, &params)?;
    assert_eq!(bytes(&db, &before, "module")?, b"drift");
    capture(&mut db, &root, "after", &params)?;
    forget(&root);
    assert_eq!(
        db.query_row("SELECT count(*) FROM checkpoint_cache", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    db.execute("DELETE FROM turns WHERE thread='two'", [])?;
    assert!(!has_cached(&db, &root));
    assert!(take(&db, &root)?.is_empty());
    Ok(())
}

#[test]
fn corrupt_or_incompatible_disk_cache_falls_back_to_scan() -> Result<()> {
    let (_dir, root, db) = fixture()?;
    assert_eq!(take(&db, &root)?.len(), 2);
    db.execute("DELETE FROM images WHERE hash=?", [hash("clean")])?;
    assert!(!take(&db, &root)?.contains_key("other"));
    db.execute("UPDATE checkpoint_cache SET version='incompatible'", [])?;
    assert!(take(&db, &root)?.is_empty());
    db.execute(
        "UPDATE checkpoint_cache SET version=?,slots=x'00'",
        [disk::VERSION],
    )?;
    assert!(take(&db, &root)?.is_empty());
    Ok(())
}

#[test]
fn malformed_slots_are_rejected_even_with_valid_checksum() -> Result<()> {
    let (_dir, root, db) = fixture()?;
    let mut entries = take(&db, &root)?;
    let id = entries.source_turn().unwrap();
    let encoded: String = db.query_row("SELECT after FROM turns WHERE id=?", [id], |r| r.get(0))?;
    let mut snap: Snapshot = serde_json::from_str(&encoded)?;
    let (stamp, key) = entries["module"].clone();
    for name in [
        "../outside",
        "C:/root",
        "/tmp",
        ".GIT/config",
        "src\\file",
        ".env",
        "src/secret",
    ] {
        snap.files.insert(name.to_owned(), key.clone());
        entries.insert(name.to_owned(), (stamp.clone(), key.clone()));
    }
    entries.get_mut("other").unwrap().0.identity.1 = 0;
    let encoded = serde_json::to_string(&snap)?;
    db.execute("UPDATE turns SET after=? WHERE id=?", params![encoded, id])?;
    disk::save(&db, id, &snap, &encoded, &entries)?;
    let checked = disk::load(&db, &root)?;
    assert_eq!(checked.keys().collect::<Vec<_>>(), ["module"]);
    Ok(())
}
