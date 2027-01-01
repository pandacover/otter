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
            git(&self.root, &["show-ref", "--heads", "--tags"])?,
        ))
    }
}

#[test]
fn rewind_multiple_runs_and_compensate_from_git() -> Result<()> {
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
    fs::write(f.root.join("ignored"), b"private")?;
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
    assert_eq!(preview["excluded"], 0);
    assert_eq!(second, f.manifest()?);
    p["token"] = preview["token"].clone();
    let result = f.call("rewindApply", p.clone())?;
    let backup = field(&result, "recovery")?;
    assert!(backup.contains("/pre-rewind-"));
    assert_eq!(git(&f.root, &["show", &format!("{backup}:{NAME}")])?, "two");
    assert_eq!(fs::read(f.root.join("ignored"))?, b"private");
    assert!(!f.dir.join("recovery").exists());
    assert_eq!(first, f.manifest()?);
    assert_eq!(fs::read(f.root.join("remove.txt"))?, b"gone");
    assert!(!f.root.join("add.txt").exists());
    assert_eq!(fs::read(f.root.join("other.txt"))?, b"not mine");
    assert!(f.call("rewindApply", p.clone()).is_err());
    p["token"] = result["token"].clone();
    f.call("rewindUndo", p)?;
    assert!(git(&f.root, &["for-each-ref", backup])?.is_empty());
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
    let mut p = json!({"runIds":["turn"]});
    p["token"] = f.call("rewindPreview", p.clone())?["token"].clone();
    let applied = f.call("rewindApply", p.clone())?;
    assert_eq!(original, f.manifest()?);
    assert_eq!(fs::read(f.root.join("new"))?, b"personal\n");
    p["commit"] = applied["commit"].clone();
    p["token"] = applied["token"].clone();
    f.call("rewindCommit", p)?;
    assert!(f.call("history", json!({}))?.as_array().unwrap().is_empty());
    assert!(!f.dir.join("git.sqlite3").exists());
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
    for action in ["stage", "unstage", "commit", "remove", "push", "pr"] {
        let error = f.call(action, file.clone()).unwrap_err().to_string();
        assert!(error.contains("busy"), "{action}: {error}");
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
            .any(|row| row["path"] == path && row["kind"] == kind));
        assert!(f.call("diff", query.clone())?["text"]
            .as_str()
            .unwrap()
            .contains(expected));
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
    f.write(b"next edit\n")?;
    assert!(f.call("diff", payload).is_err());
    assert_eq!(f.call("history", json!({}))?[0]["complete"], false);
    f.call("after", json!({}))?;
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
fn checkout_during_a_turn_is_not_a_file_edit() -> Result<()> {
    let f = Fixture::new()?;
    git(&f.root, &["checkout", "-b", "topic"])?;
    f.write(b"branch content\n")?;
    git(&f.root, &["commit", "-am", "branch change"])?;
    git(&f.root, &["checkout", "main"])?;
    fs::write(f.root.join("dirty"), "before")?;
    let id = f.call("before", json!({}))?["id"].clone();
    git(&f.root, &["checkout", "topic"])?;
    fs::write(f.root.join("dirty"), "after")?;
    let end = f.call("after", json!({}))?;
    assert_eq!(end["available"], true, "{end}");
    let turn = f.call("turn", json!({"id":id}))?;
    assert_eq!(turn["rows"].as_array().unwrap().len(), 1);
    assert_eq!(turn["rows"][0]["path"], "dirty");
    let preview = f.call("rewindPreview", json!({"runIds":["turn"]}))?;
    assert_eq!(preview["paths"], json!(["dirty"]));
    Ok(())
}
