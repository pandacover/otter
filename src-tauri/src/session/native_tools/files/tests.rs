use super::*;

fn active() -> watch::Receiver<bool> {
    watch::channel(false).1
}

#[test]
fn batched_reads_and_search_verify_source_and_roundtrip_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    let text = "timeout=30\r\ncolor=blue\r\n";
    fs::write(root.join("src/settings.txt"), text)?;
    fs::write(root.join("other.txt"), "other\nline\n")?;
    let paths = json!(["src/settings.txt", "other.txt"]);
    let read = execute(
        root,
        "zero_read",
        json!({"paths":paths,"startLine":2,"endLine":2}),
        &active(),
    )?;
    assert_eq!(read[0]["text"], "color=blue\r\n");
    assert_eq!(read[0]["sha256"], hash(text));
    assert_eq!(read[1]["text"], "line\n");
    let changes = json!({"path":"src/settings.txt","sha256":read[0]["sha256"],
        "edits":[{"old":"blue","new":"green"},{"old":"timeout=30","new":"timeout=45"}]});
    let saved = execute(root, "zero_edit", changes.clone(), &active())?;
    assert_eq!(saved["verified"], true);
    assert_eq!(
        fs::read_to_string(root.join("src/settings.txt"))?,
        "timeout=45\r\ncolor=green\r\n"
    );
    let hits = execute(
        root,
        "zero_search",
        json!({"paths":paths,"query":"timeout=45"}),
        &active(),
    )?;
    assert_eq!(hits[0]["sha256"], saved["sha256"]);
    assert_eq!(hits[0]["matches"], json!([{"line":1,"text":"timeout=45"}]));
    assert_eq!(hits[1]["count"], 0);
    assert!(execute(root, "zero_edit", changes, &active()).is_err());
    Ok(())
}

#[test]
fn denied_stale_ambiguous_or_cancelled_edit_leaves_no_partial_result() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("text"), "aaa def")?;
    let execute_edit = |digest: String, edits: Value, cancel| {
        execute(
            root,
            "zero_edit",
            json!({"path":"text","sha256":digest,"edits":edits}),
            &cancel,
        )
    };
    for edits in [
        json!([{"old":"aa","new":"zz"}]),
        json!([{"old":"def","new":"hi"},{"old":"de","new":"bye"}]),
        json!([{"old":"def","new":"z"},{"old":"missing","new":""}]),
        json!([{"old":"","new":""}]),
    ] {
        assert!(execute_edit(hash("aaa def"), edits, active()).is_err());
    }
    let valid = json!([{"old":"def","new":"changed"}]);
    assert!(execute_edit(hash("aaa def"), valid.clone(), watch::channel(true).1).is_err());
    assert!(execute_edit(hash("aaa def!"), valid, active()).is_err());
    assert_eq!(fs::read_to_string(root.join("text"))?, "aaa def");
    assert_eq!(fs::read_dir(root)?.count(), 1);
    Ok(())
}

#[test]
fn rejects_unbounded_binary_linked_and_non_workspace_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let read = |name: &str| execute(root, "zero_read", json!({"paths":[name]}), &active());
    fs::write(root.join("ok"), "regular")?;
    fs::write(root.join("binary"), [0, 1, 2])?;
    fs::write(root.join("oversize"), vec![b'x'; OUTPUT_LIMIT + 1])?;
    fs::create_dir(root.join(".git"))?;
    fs::write(root.join(".git/secret"), "secret")?;
    for path in [
        "binary",
        "oversize",
        ".git/secret",
        "../ok",
        "./ok",
        "/ok",
        "NUL",
        "C:/other",
        "ok:ads",
        r"other\ok",
        "ok.",
    ] {
        assert!(read(path).is_err(), "{path}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("ok"), root.join("link"))?;
        assert!(read("link").is_err());
    }
    fs::hard_link(root.join("ok"), root.join("alias"))?;
    assert!(read("alias").is_err());
    Ok(())
}
