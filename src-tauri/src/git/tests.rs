use super::*;

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    dir: PathBuf,
}
const NAME: &str = "résumé file.txt";
impl Fixture {
    fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("test repo");
        fs::create_dir(&root)?;
        git(&root, &["init", "--initial-branch=main"])?;
        for (k, v) in [
            ("user.name", "Test"),
            ("user.email", "fixture@example.invalid"),
            ("commit.gpgSign", "false"),
            ("core.autocrlf", "false"),
            ("core.hooksPath", ".git/hooks"),
        ] {
            git(&root, &["config", "--local", k, v])?;
        }
        fs::write(root.join(NAME), b"original\r\n")?;
        fs::write(root.join(".gitignore"), b"ignored\n")?;
        git(&root, &["add", "--", NAME, ".gitignore"])?;
        git(&root, &["commit", "-m", "fixture"])?;
        Ok(Self {
            dir: temp.path().join("data"),
            root,
            _temp: temp,
        })
    }
    fn call(&self, action: &str, mut p: Value) -> Result<Value> {
        p["cwd"] = json!(self.root);
        p["threadId"] = json!("thread");
        p["runId"] = json!("turn");
        handle(&self.dir, action, &p)
    }
    fn write(&self, data: &[u8]) -> Result<()> {
        Ok(fs::write(self.root.join(NAME), data)?)
    }
    fn manifest(&self) -> Result<(Vec<u8>, String, String)> {
        Ok((
            fs::read(self.root.join(NAME))?,
            git(&self.root, &["ls-files", "-s", "-z"])?,
            git(&self.root, &["show-ref"])?,
        ))
    }
}

#[test]
fn rewind_multiple_runs_recovery_and_compensation() -> Result<()> {
    let f = Fixture::new()?;
    let request = |action: &str, run: &str| {
        handle(
            &f.dir,
            action,
            &json!({"cwd":f.root,"threadId":"thread","runId":run}),
        )
    };
    let first = f.manifest()?;
    fs::write(f.root.join("remove.txt"), b"gone")?;
    fs::write(f.root.join(".env"), b"never")?;
    request("before", "one")?;
    f.write(b"one")?;
    fs::write(f.root.join("add.txt"), b"new")?;
    request("after", "one")?;
    fs::write(f.root.join("other.txt"), b"not mine")?;
    request("before", "two")?;
    f.write(b"two")?;
    fs::remove_file(f.root.join("remove.txt"))?;
    request("after", "two")?;
    let second = f.manifest()?;
    let mut p = json!({"runIds":["one","two"]});
    let preview = f.call("rewindPreview", p.clone())?;
    assert_eq!(preview["paths"], json!(["add.txt", "remove.txt", NAME]));
    assert_eq!(preview["deleted"], json!(["add.txt"]));
    assert_eq!(preview["created"], json!(["remove.txt"]));
    assert_eq!(preview["excluded"], 1);
    assert_eq!(second, f.manifest()?);
    p["token"] = preview["token"].clone();
    let result = f.call("rewindApply", p.clone())?;
    let backup = Path::new(result["recovery"].as_str().unwrap());
    assert_eq!(fs::read(backup.join("files").join(NAME))?, b"two");
    assert_eq!(fs::read(backup.join("files/add.txt"))?, b"new");
    let manifest: Value = serde_json::from_slice(&fs::read(backup.join("manifest.json"))?)?;
    assert_eq!(manifest["absent"], json!(["remove.txt"]));
    assert!(!backup.join("files/.env").exists());
    assert_eq!(first, f.manifest()?);
    assert_eq!(fs::read(f.root.join("remove.txt"))?, b"gone");
    assert!(!f.root.join("add.txt").exists());
    assert_eq!(fs::read(f.root.join("other.txt"))?, b"not mine");
    assert!(f.call("rewindApply", p.clone()).is_err());
    p["token"] = result["token"].clone();
    f.call("rewindUndo", p)?;
    assert_eq!(second, f.manifest()?);
    assert_eq!(fs::read(f.root.join("add.txt"))?, b"new");
    assert!(!f.root.join("remove.txt").exists());
    Ok(())
}

#[test]
fn rewind_rejects_uncertain_histories_before_writing_any_path() -> Result<()> {
    let f = Fixture::new()?;
    f.call("before", json!({}))?;
    f.write(b"turn")?;
    fs::write(f.root.join("a.txt"), b"one")?;
    f.call("after", json!({}))?;
    assert!(f
        .call("rewindPreview", json!({"runIds":["missing"]}))
        .is_err());
    let mut p = json!({"runIds":["turn"]});
    p["token"] = f.call("rewindPreview", p.clone())?["token"].clone();
    f.write(b"outside")?;
    assert!(f.call("rewindApply", p.clone()).is_err());
    assert_eq!(fs::read(f.root.join("a.txt"))?, b"one");
    let args = json!({"cwd":f.root,"threadId":"thread","runId":"turn2"});
    handle(&f.dir, "before", &args)?;
    f.write(b"second")?;
    handle(&f.dir, "after", &args)?;
    let err = f
        .call("rewindPreview", json!({"runIds":["turn","turn2"]}))
        .unwrap_err();
    assert!(err.to_string().contains("between turns"));
    assert_eq!(fs::read(f.root.join(NAME))?, b"second");
    Ok(())
}

#[test]
fn rewind_never_removes_an_existing_file_revealed_by_ignore_changes() -> Result<()> {
    let f = Fixture::new()?;
    fs::write(f.root.join("ignored"), b"private")?;
    f.call("before", json!({}))?;
    fs::write(f.root.join(".gitignore"), b"")?;
    f.call("after", json!({}))?;
    let preview = f.call("rewindPreview", json!({"runIds":["turn"]}))?;
    assert_eq!(preview["paths"], json!([".gitignore"]));
    assert_eq!(preview["excluded"], 1);
    f.call(
        "rewindApply",
        json!({"runIds":["turn"],"token":preview["token"]}),
    )?;
    assert_eq!(fs::read(f.root.join("ignored"))?, b"private");
    Ok(())
}

#[test]
fn rewind_shared_checkout_attributes_verified_edits_only() -> Result<()> {
    let f = Fixture::new()?;
    fs::write(f.root.join("peer"), b"original")?;
    let mut peer = json!({"cwd":f.root,"threadId":"peer","runId":"two"});
    let id = f.call("before", json!({}))?["id"].clone();
    handle(&f.dir, "before", &peer)?;
    f.write(b"mine")?;
    fs::write(f.root.join("peer"), b"theirs")?;
    fs::write(f.root.join("unknown"), b"shell")?;
    peer["edits"] = json!([{"path":"peer","before":hash("original"),"after":hash("theirs")}]);
    handle(&f.dir, "after", &peer)?;
    assert!(idle(&canonical(&f.root)?).is_err());
    f.call(
        "after",
        json!({"edits":[
            {"path":NAME,"before":hash("original\r\n"),"after":hash("intermediate")},
            {"path":NAME,"before":hash("intermediate"),"after":hash("mine")}
        ]}),
    )?;
    assert!(f
        .call("restorePreview", json!({"path":"peer","id":id}))
        .is_err());
    let mut p = json!({"runIds":["turn"]});
    let preview = f.call("rewindPreview", p.clone())?;
    assert_eq!(preview["paths"], json!([NAME]));
    assert_eq!(preview["excluded"], 2);
    p["token"] = preview["token"].clone();
    f.call("rewindApply", p)?;
    assert_eq!(fs::read(f.root.join(NAME))?, b"original\r\n");
    assert_eq!(fs::read(f.root.join("peer"))?, b"theirs");
    assert_eq!(fs::read(f.root.join("unknown"))?, b"shell");
    peer["runIds"] = json!(["two"]);
    assert_eq!(
        handle(&f.dir, "rewindPreview", &peer)?["paths"],
        json!(["peer"])
    );
    Ok(())
}

#[test]
fn shared_shell_overwrite_cannot_be_attributed_to_a_native_edit() -> Result<()> {
    let f = Fixture::new()?;
    let turn = f.call("before", json!({}))?;
    f.write(b"mine")?;
    // A peer joined during this run. Its checkpoint may not yet have started
    // when this run publishes its final snapshot, so the lease flag matters.
    f.write(b"peer shell")?;
    f.call(
        "after",
        json!({"shared":true,"edits":[
            {"path":NAME,"before":hash("original\r\n"),"after":hash("mine")}
        ]}),
    )?;
    let preview = f.call("rewindPreview", json!({"runIds":["turn"]}))?;
    assert_eq!(preview["paths"], json!([]));
    assert_eq!(preview["excluded"], 1);
    assert!(f
        .call("restorePreview", json!({"id":turn["id"],"path":NAME}))
        .is_err());
    assert_eq!(fs::read(f.root.join(NAME))?, b"peer shell");
    Ok(())
}

#[test]
fn thread_summary_compares_tracked_edits_with_the_local_upstream() -> Result<()> {
    let repo = Fixture::new()?;
    let summary = || repo.call("threadSummary", json!({}));
    let clean = summary()?;
    assert_eq!(clean["base"], "HEAD");
    assert_eq!(clean["branch"], "main");
    assert_eq!(clean["added"], 0);
    git(&repo.root, &["branch", "baseline"])?;
    let branches = repo.call("branchRefs", json!({}))?;
    assert!(branches.as_array().unwrap().contains(&json!("baseline")));
    assert!(branches.as_array().unwrap().contains(&json!("main")));
    git(&repo.root, &["branch", "--set-upstream-to=baseline"])?;
    repo.write(b"committed\n")?;
    git(&repo.root, &["commit", "-am", "one change"])?;
    repo.write(b"committed\nmore\n")?;
    let delta = summary()?;
    assert_eq!(delta["base"], "baseline");
    assert_eq!(delta["added"], 2);
    assert_eq!(delta["removed"], 1);
    assert!(thread_summary(repo._temp.path())["branch"].is_null());
    Ok(())
}

#[test]
fn combined_checkout_read_distinguishes_unborn_attached_and_detached() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = canonical(temp.path())?;
    git(&root, &["init", "--initial-branch=feature/new"])?;
    let unborn = state(&root)?;
    assert_eq!(unborn.branch, "feature/new");
    assert!(unborn.head.is_empty());

    let f = Fixture::new()?;
    let root = canonical(&f.root)?;
    let head = line(&root, &["rev-parse", "--verify", "HEAD"])?;
    git(&root, &["tag", "main"])?;
    let attached = state(&root)?;
    assert_eq!(attached.branch, "main");
    assert_eq!(attached.head, head);
    git(&root, &["checkout", "--detach", "HEAD"])?;
    let detached = state(&root)?;
    assert!(detached.branch.is_empty());
    assert_eq!(detached.head, head);
    assert_eq!(detached.identity, attached.identity);
    Ok(())
}

#[test]
fn checkpoint_candidates_match_git_lists_with_ignored_and_untracked_files() -> Result<()> {
    let f = Fixture::new()?;
    let root = canonical(&f.root)?;
    fs::write(root.join("ignored"), "force added")?;
    git(&root, &["add", "-f", "ignored"])?;
    git(&root, &["mv", NAME, "renamed file"])?;
    fs::write(root.join(NAME), "recreated")?;
    fs::create_dir(root.join("folder"))?;
    fs::write(root.join("folder/untracked file"), "nested")?;
    fs::write(root.join("folder/ignored"), "ignored untracked")?;

    let (captured, candidates) = checkpoint_state(&root)?;
    assert_eq!(captured, state(&root)?);
    assert_eq!(
        captured.index,
        hash(git(&root, &["ls-files", "--stage", "-z"])?)
    );
    let mut expected: Paths = git(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?
    .split_terminator('\0')
    .map(str::to_owned)
    .collect();
    expected.remove("ignored");
    assert_eq!(candidates, expected);
    assert!(candidates.contains(NAME));
    assert!(candidates.contains("folder/untracked file"));
    assert!(!candidates.contains("folder/ignored"));
    assert!(state(&root.join("folder")).is_err());
    Ok(())
}

#[test]
fn preserves_index_refs_crlf_and_untracked_edits() -> Result<()> {
    let f = Fixture::new()?;
    f.write(b"staged\r\n")?;
    git(&f.root, &["add", "--", NAME])?;
    f.write(b"my edits\r\n")?;
    fs::write(f.root.join("new"), b"personal\n")?;
    let original = f.manifest()?;
    let id = f.call("before", json!({}))?["id"].clone();
    f.write(b"task\n")?;
    fs::write(f.root.join("new"), b"changed")?;
    f.call("after", json!({}))?;
    let turn = f.call("turn", json!({"id":id}))?;
    assert_eq!(turn["rows"].as_array().unwrap().len(), 2);
    let summary = &f.call("summaries", json!({}))?[0];
    assert_eq!(summary["id"], id);
    assert_eq!(summary["count"], 2);
    assert_eq!(summary["runId"], "turn");
    assert!(turn["initial"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["path"] == NAME && c["staged"] == "M" && c["unstaged"] == "M"));
    let mut p = json!({"id":id,"path":NAME});
    let preview = f.call("restorePreview", p.clone())?;
    assert!(preview["diff"].as_str().unwrap().contains("+my edits"));
    p["token"] = preview["token"].clone();
    let recovery = f.call("restore", p.clone())?;
    assert_eq!(fs::read(recovery["recovery"].as_str().unwrap())?, b"task\n");
    assert_eq!(original, f.manifest()?);
    assert_eq!(fs::read(f.root.join("new"))?, b"changed");
    assert!(f.call("restore", p).is_err());
    Ok(())
}

#[test]
fn external_edit_and_index_drift_block_restore() -> Result<()> {
    let f = Fixture::new()?;
    let id = f.call("before", json!({}))?["id"].clone();
    f.write(b"task")?;
    f.call("after", json!({}))?;
    let mut p = json!({"path":NAME,"id":id});
    p["token"] = f.call("restorePreview", p.clone())?["token"].clone();
    f.write(b"outside")?;
    let original = f.manifest()?;
    assert!(f.call("restore", p.clone()).is_err());
    assert_eq!(original, f.manifest()?);
    f.write(b"task")?;
    git(&f.root, &["add", "--", NAME])?;
    let original = f.manifest()?;
    assert!(f.call("restore", p).is_err());
    assert_eq!(original, f.manifest()?);
    Ok(())
}

#[test]
fn exclusions_rename_and_missing_file_feedback() -> Result<()> {
    let f = Fixture::new()?;
    for name in ["ignored", ".env", "credentials.txt"] {
        fs::write(f.root.join(name), "private")?;
    }
    fs::write(f.root.join("binary"), [1, 0, 2])?;
    fs::write(f.root.join("big"), vec![b'a'; MAX_FILE + 1])?;
    let start = f.call("before", json!({}))?;
    assert_eq!(start["excluded"], 4);
    assert_eq!(start["captured"], 2);
    let mut comment = json!({"path":NAME,"mode":"file"});
    comment["revision"] = f.call("read", comment.clone())?["revision"].clone();
    git(&f.root, &["mv", "--", NAME, "moved.txt"])?;
    let end = f.call("after", json!({}))?;
    let status = f.call("status", json!({}))?;
    assert!(status["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["from"] == NAME && c["path"] == "moved.txt"));
    assert!(f
        .call("restorePreview", json!({"id":end["id"],"path":NAME}))
        .is_err());
    assert_eq!(
        f.call("validate", json!({"comments":[comment]}))?["stale"],
        json!([NAME])
    );
    for path in ["binary", "big", "../private", ".git/config", NAME] {
        assert!(f.call("read", json!({"path":path,"mode":"file"})).is_err());
    }
    Ok(())
}

#[test]
fn shared_writers_exclude_git_mutations_even_before_the_first_checkpoint() -> Result<()> {
    let f = Fixture::new()?;
    f.write(b"unstaged")?;
    let first = crate::lease::interactive(&f.root).map_err(anyhow::Error::msg)?;
    let second = crate::lease::interactive(&f.root).map_err(anyhow::Error::msg)?;
    let original = f.manifest()?;
    f.call("status", json!({}))?;
    let mut file = json!({"path":NAME});
    file["token"] = f.call("stagePreview", file.clone())?["token"].clone();
    for action in [
        "stage", "unstage", "commit", "restore", "remove", "push", "pr",
    ] {
        let error = f.call(action, file.clone()).unwrap_err().to_string();
        assert!(error.contains("Another task"), "{action}: {error}");
    }
    // The new checkout is independent. Its creation must remain available.
    let checkout = f.call("worktree", json!({"branch":"task/parallel","base":"HEAD"}))?;
    assert!(Path::new(field(&checkout, "path")?).is_dir());
    drop(first);
    assert!(f.call("stage", file.clone()).is_err());
    assert_eq!(original.1, f.manifest()?.1);
    drop(second);
    f.call("stage", file)?;
    assert_ne!(original.1, f.manifest()?.1);
    Ok(())
}

#[test]
fn isolated_checkout_requires_ownership_and_no_active_or_dirty_work() -> Result<()> {
    let f = Fixture::new()?;
    f.write(b"unstaged")?;
    let original = f.manifest()?;
    let p = json!({"branch":"task/one","base":"HEAD"});
    let info = f.call("worktree", p.clone())?;
    assert!(f.call("worktree", p).is_err());
    let path = Path::new(info["path"].as_str().unwrap());
    assert_eq!(fs::read(path.join(NAME))?, b"original\r\n");
    let remove = json!({"path":path,"branch":"task/one","base":info["base"]});
    let lock = crate::lease::acquire(path).map_err(anyhow::Error::msg)?;
    assert!(f.call("remove", remove.clone()).is_err());
    drop(lock);
    fs::write(path.join("ignored"), "keep")?;
    assert!(f.call("remove", remove.clone()).is_err());
    fs::remove_file(path.join("ignored"))?;
    git(path, &["update-index", "--assume-unchanged", "--", NAME])?;
    fs::write(path.join(NAME), b"hidden edit")?;
    assert!(f.call("remove", remove.clone()).is_err());
    assert_eq!(fs::read(path.join(NAME))?, b"hidden edit");
    fs::write(path.join(NAME), b"original\r\n")?;
    git(path, &["update-index", "--no-assume-unchanged", "--", NAME])?;
    git(&f.root, &["worktree", "lock", path.to_str().unwrap()])?;
    assert!(f.call("remove", remove.clone()).is_err());
    git(&f.root, &["worktree", "unlock", path.to_str().unwrap()])?;
    f.call("remove", remove)?;
    assert!(!path.exists());
    let now = f.manifest()?;
    assert_eq!(original.0, now.0);
    assert_eq!(original.1, now.1);
    assert!(now.2.contains("refs/heads/task/one"));
    Ok(())
}

#[test]
fn delivery_rechecks_staged_set_and_preserves_failed_hook_edits() -> Result<()> {
    let f = Fixture::new()?;
    f.write(b"candidate")?;
    let mut file = json!({"path":NAME});
    file["token"] = f.call("stagePreview", file.clone())?["token"].clone();
    f.call("stage", file)?;
    let mut p = json!({"message":"commit preview"});
    p["token"] = f.call("commitPreview", p.clone())?["token"].clone();
    fs::write(f.root.join("other"), "unrelated")?;
    git(&f.root, &["add", "--", "other"])?;
    let original = f.manifest()?;
    assert!(f.call("commit", p.clone()).is_err());
    assert_eq!(original, f.manifest()?);
    fs::write(
        f.root.join(".git/hooks/pre-commit"),
        "#!/bin/sh\necho veto >&2\nexit 1\n",
    )?;
    p["token"] = f.call("commitPreview", p.clone())?["token"].clone();
    assert!(f
        .call("commit", p)
        .unwrap_err()
        .to_string()
        .contains("veto"));
    assert_eq!(original, f.manifest()?);
    Ok(())
}

#[test]
fn added_and_deleted_files_are_reviewable_without_automatic_reversal() -> Result<()> {
    let f = Fixture::new()?;
    let id = f.call("before", json!({}))?["id"].clone();
    fs::remove_file(f.root.join(NAME))?;
    fs::write(f.root.join("added"), b"new bytes\n")?;
    f.call("after", json!({}))?;
    let turn = f.call("turn", json!({"id":id}))?;
    let rows = turn["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (path, kind, expected) in [(NAME, "D", "-original"), ("added", "A", "+new bytes")] {
        let query = json!({"id":id,"mode":"turn","path":path});
        assert!(rows
            .iter()
            .any(|row| row["path"] == path && row["kind"] == kind && row["reason"].is_string()));
        assert!(f.call("diff", query.clone())?["text"]
            .as_str()
            .unwrap()
            .contains(expected));
        assert!(f.call("restorePreview", query).is_err());
    }
    Ok(())
}

#[test]
fn changed_push_destination_blocks_delivery() -> Result<()> {
    let f = Fixture::new()?;
    let first = f.dir.join("first.git");
    let second = f.dir.join("second.git");
    for path in [&first, &second] {
        git(&f.root, &["init", "--bare", path.to_str().unwrap()])?;
    }
    git(
        &f.root,
        &["remote", "add", "origin", first.to_str().unwrap()],
    )?;
    let info = f.call("pushPreview", json!({}))?;
    git(
        &f.root,
        &["remote", "set-url", "origin", second.to_str().unwrap()],
    )?;
    let original = f.manifest()?;
    assert!(f.call("push", json!({"token":info["token"]})).is_err());
    assert_eq!(original, f.manifest()?);
    for path in [&first, &second] {
        assert!(git(path, &["for-each-ref"])?.is_empty());
    }
    Ok(())
}

#[test]
fn plain_folder_and_missing_cli_are_explicit() -> Result<()> {
    let temp = tempfile::tempdir()?;
    assert!(run(temp.path(), "zero-missing-git-123.exe", &[], false)
        .unwrap_err()
        .to_string()
        .contains("PATH"));
    let payload = json!({"cwd":temp.path(),"threadId":"plain","runId":"plain"});
    let dir = temp.path().join("data");
    assert_eq!(handle(&dir, "before", &payload)?["available"], false);
    assert_eq!(handle(&dir, "after", &payload)?["available"], false);
    assert!(handle(&dir, "files", &payload)?["entries"].is_array());
    Ok(())
}

#[test]
fn interrupted_review_uses_live_bytes_and_never_enables_restore() -> Result<()> {
    let f = Fixture::new()?;
    let id = f.call("before", json!({}))?["id"].clone();
    f.write(b"partial edit\n")?;
    let turn = f.call("turn", json!({"id":id}))?;
    assert_eq!(turn["complete"], false);
    let row = &turn["rows"][0];
    assert_eq!(row["path"], NAME);
    let payload = json!({"id":id,"path":NAME,"mode":"live","liveHash":row["liveHash"]});
    assert!(f.call("diff", payload.clone())?["text"]
        .as_str()
        .unwrap()
        .contains("+partial edit"));
    assert!(f.call("restorePreview", payload.clone()).is_err());
    f.write(b"next edit\n")?;
    assert!(f.call("diff", payload).is_err());
    assert_eq!(f.call("history", json!({}))?[0]["complete"], false);
    f.call("after", json!({}))?;
    Ok(())
}

#[test]
fn purge_only_deleted_threads_keeps_shared_images_and_checkout() -> Result<()> {
    let f = Fixture::new()?;
    fs::create_dir_all(&f.dir)?;
    let sessions = Connection::open(f.dir.join("session.sqlite"))?;
    sessions.execute_batch(
        "CREATE TABLE threads(id TEXT PRIMARY KEY); INSERT INTO threads VALUES ('keep')",
    )?;
    for thread in ["keep", "deleted"] {
        let args = json!({"cwd":f.root,"threadId":thread,"runId":"r"});
        handle(&f.dir, "before", &args)?;
        if thread == "deleted" {
            f.write(b"unique\n")?;
        }
        handle(&f.dir, "after", &args)?;
    }
    let saved = f.manifest()?;
    let storage = handle(&f.dir, "checkpointStorage", &json!({}))?;
    assert_eq!(storage["count"], 2);
    assert_eq!(storage["orphaned"], 1);
    assert!(handle(&f.dir, "purgeDeleted", &json!({})).is_err());
    let result = handle(&f.dir, "purgeDeleted", &json!({"confirmed":true}))?;
    assert_eq!(result["deleted"], 1);
    assert_eq!(saved, f.manifest()?);
    let db = database(&f.dir)?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM blobs", [], |r| r.get::<_, i64>(0))?,
        2
    );
    assert_eq!(
        db.query_row("SELECT thread FROM turns", [], |r| r.get::<_, String>(0))?,
        "keep"
    );
    Ok(())
}

#[test]
fn compare_commits_and_branch_ignores_live_changes() -> Result<()> {
    let f = Fixture::new()?;
    git(&f.root, &["branch", "base"])?;
    f.write(b"committed\n")?;
    git(&f.root, &["commit", "-am", "second"])?;
    f.write(b"local edit\n")?;
    for (mode, reference) in [("branch", "base"), ("commit", "HEAD"), ("commit", "base")] {
        let row = f.call(
            "compareRevision",
            json!({"reference":reference,"mode":mode}),
        )?;
        assert!(row["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["path"] == NAME));
        let diff = f.call(
            "diff",
            json!({"path":NAME,"mode":mode,"baseId":row["baseId"],"headId":row["headId"]}),
        )?;
        let text = diff["text"].as_str().unwrap();
        assert!(!text.contains("local edit"));
        assert!(text.contains(if row["baseId"] == "" {
            "+original"
        } else {
            "+committed"
        }));
    }
    assert!(f
        .call(
            "compareRevision",
            json!({"mode":"branch","reference":"--help"})
        )
        .is_err());
    Ok(())
}

#[test]
fn retention_keeps_only_a_marker_for_the_ninth_oldest_run() -> Result<()> {
    let f = Fixture::new()?;
    // Reuse a valid baseline to exercise pruning without scanning nine times.
    let id = f.call("before", json!({}))?["id"].as_i64().unwrap();
    f.call("after", json!({}))?;
    let db = database(&f.dir)?;
    for n in 1..8 {
        db.execute(
            "INSERT INTO turns(root,thread,run,started,before,after)
                    SELECT root,thread,?,started,before,after FROM turns WHERE id=?",
            params![format!("r{n}"), id],
        )?;
    }
    let p = json!({"cwd":f.root,"threadId":"thread","runId":"last"});
    handle(&f.dir, "before", &p)?;
    handle(&f.dir, "after", &p)?;
    assert_eq!(f.call("history", json!({}))?.as_array().unwrap().len(), 8);
    let summaries = f.call("summaries", json!({}))?;
    assert!(summaries
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["runId"] == "turn" && s["expired"] == true));
    assert!(f.call("turn", json!({"id":id})).is_err());
    Ok(())
}
