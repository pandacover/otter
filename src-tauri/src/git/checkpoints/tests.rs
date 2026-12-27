use super::*;

pub(super) fn fixture() -> Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let root = canonical(dir.path())?;
    git(&root, &["init", "--initial-branch=main"])?;
    fs::write(root.join("settings"), "timeout=30")?;
    fs::write(root.join("other"), "unchanged")?;
    git(&root, &["add", "settings", "other"])?;
    commit_fixture(&root)?;
    Ok((dir, root))
}

pub(super) fn commit_fixture(root: &Path) -> Result<()> {
    git(
        root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.git/hooks",
            "commit",
            "-m",
            "fixture",
        ],
    )?;
    Ok(())
}

#[test]
fn clean_reuse_rechecks_file_identity_and_change_time() -> Result<()> {
    let (_dir, root) = fixture()?;
    // Even when Git deliberately hides the change, a same-size edit with a
    // restored last-write time must not get an old preimage.
    git(&root, &["update-index", "--assume-unchanged", "settings"])?;
    let before = snapshot(&root, Some(&cache::Entries::new()))?;
    let path = root.join("settings");
    let modified = path.metadata()?.modified()?;
    std::thread::sleep(Duration::from_millis(30));
    fs::write(&path, "timeout=45")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    let after = snapshot(&root, Some(&before.stamps))?;
    assert!(after.snap.state.changes.is_empty());
    assert_eq!(after.reused, 1);
    assert_eq!(after.snap.files["settings"], hash("timeout=45"));
    assert!(after.blobs[&hash("unchanged")].is_none());
    fs::remove_file(&path)?;
    fs::write(&path, "timeout=60")?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    let replacement = snapshot(&root, Some(&after.stamps))?;
    assert_eq!(replacement.snap.files["settings"], hash("timeout=60"));
    Ok(())
}

#[test]
fn next_turn_captures_external_edits_and_keeps_reused_blobs_after_purge() -> Result<()> {
    let (_dir, root) = fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    let previous = json!({"threadId":"one","runId":"first"});
    capture(&mut db, &root, "before", &previous)?;
    capture(&mut db, &root, "after", &previous)?;
    fs::write(root.join("settings"), "timeout=45")?;
    fs::write(root.join("notes"), "external")?;
    let mut current = json!({"threadId":"two","runId":"second"});
    current["id"] = capture(&mut db, &root, "before", &current)?["id"].clone();
    fs::write(root.join("settings"), "timeout=60")?;
    fs::write(root.join("notes"), "api_key=private1234")?;
    capture(&mut db, &root, "after", &current)?;
    db.execute_batch(
        "DELETE FROM turns WHERE thread='one';
         DELETE FROM blobs WHERE NOT EXISTS (SELECT 1 FROM images WHERE images.hash=blobs.hash);",
    )?;
    let (before, after) = load(&db, &root, &current)?;
    let after = after.unwrap();
    assert_eq!(bytes(&db, &before, "settings")?, b"timeout=45");
    assert_eq!(bytes(&db, &after, "settings")?, b"timeout=60");
    assert_eq!(bytes(&db, &before, "notes")?, b"external");
    assert_eq!(after.gaps["notes"], "Potential credential");
    assert_eq!(bytes(&db, &after, "other")?, b"unchanged");
    // A deleted source turn cannot supply cache hits for another capture.
    db.execute_batch("DELETE FROM turns; DELETE FROM blobs;")?;
    let next = json!({"threadId":"three","runId":"third"});
    assert_eq!(capture(&mut db, &root, "before", &next)?["reused"], 0);
    capture(&mut db, &root, "after", &next)?;
    Ok(())
}

#[test]
fn mixed_parallel_hits_and_misses_match_a_fresh_scan() -> Result<()> {
    let (_dir, root) = fixture()?;
    let folder = root.join("src");
    fs::create_dir(&folder)?;
    let paths: Vec<_> = (0..70).map(|i| format!("src/module-{i:02}")).collect();
    for path in &paths {
        fs::write(root.join(path), path)?;
    }
    git(&root, &["add", "src"])?;
    commit_fixture(&root)?;
    // Keep these misses interleaved with clean files across several batches.
    // Dirty paths otherwise get inspected first, outside the fast path.
    let mut args = vec!["update-index", "--assume-unchanged", "--"];
    args.extend(paths.iter().map(String::as_str));
    git(&root, &args)?;
    let first = snapshot(&root, Some(&cache::Entries::new()))?;
    for i in [0, 8, 15, 17, 28, 30, 31, 32, 59, 63, 69] {
        fs::write(root.join(&paths[i]), format!("changed-{i}"))?;
    }
    fs::write(root.join(&paths[24]), "token = private123")?;
    fs::write(root.join(&paths[25]), [0, 1, 2])?;
    let incremental = snapshot(&root, Some(&first.stamps))?;
    let fresh = snapshot(&root, None)?;
    assert!(incremental.snap.state.changes.is_empty());
    assert_eq!(incremental.snap.files, fresh.snap.files);
    assert_eq!(incremental.snap.gaps, fresh.snap.gaps);
    assert_eq!(incremental.snap.gaps[&paths[24]], "Potential credential");
    assert_eq!(incremental.snap.gaps[&paths[25]], "Binary");
    Ok(())
}

#[test]
fn open_writer_with_restored_mtime_cannot_reuse_stale_contents() -> Result<()> {
    let (_dir, root) = fixture()?;
    git(&root, &["update-index", "--assume-unchanged", "settings"])?;
    let before = snapshot(&root, Some(&cache::Entries::new()))?;
    let path = root.join("settings");
    let modified = path.metadata()?.modified()?;
    let mut writer = fs::File::options().write(true).open(&path)?;
    writer.write_all(b"timeout=45")?;
    writer.sync_all()?;
    writer.set_modified(modified)?;
    // On Windows the directory entry may still describe the old file until
    // the writer closes. The contents are already visible to an ordinary read.
    let during = snapshot(&root, Some(&before.stamps))?;
    assert_eq!(fs::read(&path)?, b"timeout=45");
    drop(writer);
    assert!(during.snap.state.changes.is_empty());
    assert_eq!(during.snap.files["settings"], hash("timeout=45"));
    Ok(())
}

#[test]
fn edits_through_a_new_hard_link_do_not_reuse_old_checkpoint_bytes() -> Result<()> {
    let (_dir, root) = fixture()?;
    let elsewhere = tempfile::tempdir()?;
    git(&root, &["update-index", "--assume-unchanged", "settings"])?;
    let before = snapshot(&root, Some(&cache::Entries::new()))?;
    let path = root.join("settings");
    let alias = elsewhere.path().join("alias");
    let modified = path.metadata()?.modified()?;
    fs::hard_link(&path, &alias)?;
    fs::write(&alias, "timeout=75")?;
    fs::File::options()
        .write(true)
        .open(&alias)?
        .set_modified(modified)?;
    let after = snapshot(&root, Some(&before.stamps))?;
    assert_eq!(fs::read(&path)?, b"timeout=75");
    assert!(after.snap.state.changes.is_empty());
    assert_eq!(after.snap.files["settings"], hash("timeout=75"));
    Ok(())
}

#[test]
fn followup_preserves_hidden_external_edit_and_rejects_later_drift() -> Result<()> {
    let (_dir, root) = fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    git(&root, &["update-index", "--assume-unchanged", "settings"])?;
    let path = root.join("settings");
    let modified = path.metadata()?.modified()?;
    let edit = |value: &str| -> Result<()> {
        fs::write(&path, value)?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(modified)?;
        Ok(())
    };
    let first = json!({"threadId":"task","runId":"one"});
    capture(&mut db, &root, "before", &first)?;
    capture(&mut db, &root, "after", &first)?;

    // A program outside Zero updates the file between prompts. Both Git status
    // and the last-write time still match the previous end checkpoint.
    edit("timeout=45")?;
    let mut next = json!({"threadId":"task","runId":"two","path":"settings"});
    next["id"] = capture(&mut db, &root, "before", &next)?["id"].clone();
    edit("timeout=60")?;
    capture(&mut db, &root, "after", &next)?;
    let (before, after) = load(&db, &root, &next)?;
    assert!(before.state.changes.is_empty());
    assert_eq!(bytes(&db, &before, "settings")?, b"timeout=45");
    assert_eq!(bytes(&db, &after.unwrap(), "settings")?, b"timeout=60");
    next["token"] = review(&db, &root, "restorePreview", &next)?["token"].clone();
    edit("timeout=90")?;
    assert!(restore(data.path(), &db, &root, &next).is_err());
    assert_eq!(fs::read(&path)?, b"timeout=90");

    edit("timeout=60")?;
    next["token"] = review(&db, &root, "restorePreview", &next)?["token"].clone();
    restore(data.path(), &db, &root, &next)?;
    assert_eq!(fs::read(&path)?, b"timeout=45");
    Ok(())
}

#[test]
fn changing_local_excludes_rechecks_tracked_and_untracked_paths() -> Result<()> {
    let (_dir, root) = fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    let exclude = root.join(".git/info/exclude");
    fs::create_dir_all(exclude.parent().unwrap())?;
    fs::write(root.join("notes"), "first")?;
    let p = json!({"threadId":"task","runId":"one"});
    capture(&mut db, &root, "before", &p)?;
    capture(&mut db, &root, "after", &p)?;

    // The exclude file lives outside the working tree. Directory contents,
    // HEAD and the index can all stay the same while eligibility changes.
    fs::write(&exclude, "/settings\n/notes\n")?;
    let mut next = json!({"threadId":"task","runId":"two"});
    next["id"] = capture(&mut db, &root, "before", &next)?["id"].clone();
    fs::write(root.join("settings"), "timeout=40")?;
    fs::write(root.join("notes"), "next")?;
    fs::write(&exclude, "")?;
    capture(&mut db, &root, "after", &next)?;
    let (before, after) = load(&db, &root, &next)?;
    let after = after.unwrap();
    for path in ["settings", "notes"] {
        assert!(!before.files.contains_key(path));
        assert!(!before.gaps.contains_key(path));
        assert!(safe(&before, &after, &after.state, path).is_err());
    }
    assert_eq!(bytes(&db, &after, "settings")?, b"timeout=40");
    assert_eq!(bytes(&db, &after, "notes")?, b"next");
    Ok(())
}

#[test]
fn swapped_directory_and_moved_or_deleted_files_invalidate_old_paths() -> Result<()> {
    let (_dir, root) = fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    let folder = root.join("nested");
    let file = folder.join("config");
    fs::create_dir(&folder)?;
    fs::write(&file, "old")?;
    let modified = file.metadata()?.modified()?;
    git(&root, &["add", "nested/config"])?;
    commit_fixture(&root)?;
    git(
        &root,
        &["update-index", "--assume-unchanged", "nested/config"],
    )?;
    let mut p = json!({"threadId":"task","runId":"one"});
    p["id"] = capture(&mut db, &root, "before", &p)?["id"].clone();
    fs::rename(&folder, root.join("moved"))?;
    fs::create_dir(&folder)?;
    fs::write(&file, "new")?;
    fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(modified)?;
    fs::rename(root.join("other"), root.join("renamed"))?;
    fs::remove_file(root.join("settings"))?;
    capture(&mut db, &root, "after", &p)?;
    let (before, after) = load(&db, &root, &p)?;
    let after = after.unwrap();
    assert_eq!(bytes(&db, &before, "nested/config")?, b"old");
    assert_eq!(bytes(&db, &after, "nested/config")?, b"new");
    assert_eq!(bytes(&db, &after, "moved/config")?, b"old");
    assert_eq!(bytes(&db, &after, "renamed")?, b"unchanged");
    for path in ["settings", "other"] {
        assert!(!after.files.contains_key(path));
        assert!(safe(&before, &after, &after.state, path).is_err());
    }
    Ok(())
}

#[test]
fn failed_database_write_does_not_strand_the_checkout() -> Result<()> {
    let (_dir, root) = fixture()?;
    let mut db = Connection::open_in_memory()?;
    let args = json!({"threadId":"one","runId":"first"});
    assert!(capture(&mut db, &root, "before", &args).is_err());
    idle(&root)
}

#[cfg(windows)]
#[test]
fn followup_reuses_exact_end_but_external_dirty_edits_force_fresh_baseline() -> Result<()> {
    let (_dir, root) = fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    let first = json!({"threadId":"task","runId":"first"});
    capture(&mut db, &root, "before", &first)?;
    fs::write(root.join("settings"), b"timeout=42")?;
    capture(&mut db, &root, "after", &first)?;
    let mut second = json!({"threadId":"task","runId":"second"});
    let info = capture(&mut db, &root, "before", &second)?;
    if watch::available() {
        assert_eq!(info["directReuse"], true);
        assert_eq!(info["reused"], 2);
        assert_eq!(info["avoidedOpens"], 1);
    }
    second["id"] = info["id"].clone();
    capture(&mut db, &root, "after", &second)?;
    db.execute("DELETE FROM turns WHERE run='first'", [])?;
    let (start, _) = load(&db, &root, &second)?;
    assert_eq!(bytes(&db, &start, "settings")?, b"timeout=42");
    assert_eq!(bytes(&db, &start, "other")?, b"unchanged");
    // The Git status is still .M and the path set is unchanged.
    fs::write(root.join("settings"), b"timeout=55")?;
    let mut third = json!({"threadId":"task","runId":"third"});
    let info = capture(&mut db, &root, "before", &third)?;
    assert_eq!(info["directReuse"], false);
    third["id"] = info["id"].clone();
    capture(&mut db, &root, "after", &third)?;
    assert_eq!(
        bytes(&db, &load(&db, &root, &third)?.0, "settings")?,
        b"timeout=55"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn cold_snapshot_uses_git_objects_and_rejects_uncertain_worktree_bytes() -> Result<()> {
    let (_dir, root) = fixture()?;
    git(&root, &["config", "core.autocrlf", "false"])?;
    git(&root, &["config", "index.version", "2"])?;
    fs::create_dir(root.join("src"))?;
    for i in 0..100 {
        fs::write(root.join(format!("src/{i}.txt")), format!("stable-{i}"))?;
    }
    fs::write(
        root.join(".gitattributes"),
        "converted text eol=crlf\nopaque filter=fixture\n",
    )?;
    fs::write(root.join("converted"), b"first\r\nsecond\r\n")?;
    fs::write(root.join("opaque"), b"opaque")?;
    fs::write(root.join("private"), b"password=12345678")?;
    fs::write(root.join("binary"), b"\0binary")?;
    git(&root, &["add", "."])?;
    commit_fixture(&root)?;
    git(&root, &["update-index", "--index-version=2"])?;
    git(&root, &["update-index", "--assume-unchanged", "src/1.txt"])?;
    fs::write(root.join("src/1.txt"), b"hidden-1")?;
    fs::write(root.join("src/2.txt"), b"edited-2")?;
    let empty = cache::Entries::new();
    let baseline = snapshot(&root, Some(&empty))?;
    let fresh = snapshot(&root, None)?;
    assert_eq!(baseline.snap.files, fresh.snap.files);
    assert_eq!(baseline.snap.gaps, fresh.snap.gaps);
    assert_eq!(
        baseline.snap.files["converted"],
        hash(b"first\r\nsecond\r\n")
    );
    assert_eq!(baseline.snap.files["src/1.txt"], hash(b"hidden-1"));
    assert_eq!(baseline.snap.gaps["private"], "Potential credential");
    assert_eq!(baseline.snap.gaps["binary"], "Binary");
    if watch::available() {
        assert!(
            baseline.git_blobs >= 64,
            "Git blobs used: {}",
            baseline.git_blobs
        );
        assert!(baseline.git_blobs <= 101);
    }
    Ok(())
}
