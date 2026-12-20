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
