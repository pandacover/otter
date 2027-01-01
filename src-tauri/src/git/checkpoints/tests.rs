use super::*;

#[test]
fn numstat_handles_renames_tabs_and_binary_formats() -> Result<()> {
    let rows = numstat("4\t1\t\0a\0b\tfile\0-\t-\tdata\x003\t5\timg.PNG\x001\t0\tvector.svg\0")?;
    assert_eq!(
        rows,
        vec![
            json!({"previousPath":"a","path":"b\tfile","additions":4,"deletions":1}),
            json!({"path":"data","additions":0,"deletions":0}),
            json!({"path":"img.PNG","additions":0,"deletions":0}),
            json!({"path":"vector.svg","additions":1,"deletions":0}),
        ]
    );
    Ok(())
}

#[test]
fn unborn_repository_needs_no_user_identity_or_real_index() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = canonical(tmp.path())?;
    git(&root, &["init", "--initial-branch=main"])?;
    let p = json!({"threadId":"a/b", "runId":"one"});
    fs::write(root.join("first"), "initial\n")?;
    let baseline = capture(&root, "before", &p)?;
    assert_eq!(baseline["available"], true, "{baseline}");
    assert!(field(&baseline, "ref")?.ends_with("/ordinal/0"));
    fs::write(root.join("first"), "updated\n")?;
    let end = capture(&root, "after", &p)?;
    assert_eq!(end["available"], true, "{end}");
    let reference = field(&end, "ref")?;
    assert!(reference.ends_with("/ordinal/1"));
    assert_eq!(
        line(&root, &["show", "-s", "--format=%an", reference])?,
        "T3 Code"
    );
    assert!(git(&root, &["ls-files"])?.is_empty());
    assert!(git(&root, &["for-each-ref", "refs/heads"])?.is_empty());
    assert!(review(&root, "history", &json!({"threadId":"a:b"}))?
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(review(&root, "history", &p)?[0]["complete"], true);
    Ok(())
}

#[test]
fn ranges_use_git_patches_and_preserve_between_turn_edits() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = canonical(tmp.path())?;
    git(&root, &["init", "--initial-branch=main"])?;
    git(&root, &["config", "core.autocrlf", "false"])?;
    let mut p = json!({"threadId":"thread","runId":"first"});
    fs::write(root.join("file"), "original\n")?;
    fs::write(root.join(".gitignore"), "ignored\n")?;
    assert_eq!(capture(&root, "before", &p)?["available"], true);
    fs::write(root.join("file"), "first\n")?;
    fs::write(root.join("ignored"), "ignored\n")?;
    assert_eq!(capture(&root, "after", &p)?["available"], true);
    fs::write(root.join("file"), "between\n")?;
    p["runId"] = json!("second");
    assert_eq!(capture(&root, "before", &p)?["id"], 2);
    fs::write(root.join("file"), "second\n")?;
    assert_eq!(capture(&root, "after", &p)?["id"], 2);
    fs::write(root.join("file"), "outside\n")?;
    let rows = review(&root, "history", &p)?;
    assert_eq!(rows[0]["runId"], "second");
    assert_eq!(rows[1]["runId"], "first");
    let mut query = json!({"threadId":"thread", "mode":"turn", "id":2, "path":"file"});
    let patch = diff(&root, &query)?.1;
    assert!(patch.starts_with("diff --git a/file b/file\n"));
    assert!(patch.contains("-between\n+second\n"));
    query["fromTurnCount"] = json!(0);
    query["toTurnCount"] = json!(2);
    let patch = diff(&root, &query)?.1;
    assert!(patch.contains("-original\n+second\n"));
    assert_eq!(
        review(&root, "turn", &query)?["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}
