use super::*;
use tempfile::{tempdir, TempDir};

fn setup() -> (TempDir, Store, Value, Value) {
    let dir = tempdir().unwrap();
    let mut store = Store::open_profile(dir.path(), false).unwrap();
    let project = store
        .action("project", &json!({"scratch":true,"name":"日本語 Project"}))
        .unwrap();
    let thread = store
        .action(
            "create",
            &json!({"projectId":project["id"],"title":"Résumé"}),
        )
        .unwrap();
    (dir, store, project, thread)
}

#[test]
fn restore_drafts_and_expire_active_runs_without_replay() {
    let (dir, mut s, _, thread) = setup();
    let id = thread["id"].as_str().unwrap();
    let draft = json!({"threadId":id,"text":"Unsaved idea","revision":0,
        "attachments":[dir.path().join("attachment.png")]});
    assert_eq!(s.action("draft", &draft).unwrap()["revision"], 1);
    assert!(s.action("draft", &draft).is_err());
    let stash = s.action("stash", &draft).unwrap();
    s.db.execute("UPDATE threads SET native_id='saved',status='waiting',extra=json_object('runId','running')",[]).unwrap();
    assert!(s.action("delete", &draft).is_err());
    drop(s);
    let mut s = Store::open_profile(dir.path(), false).unwrap();
    let snapshot = s.action("snapshot", &Value::Null).unwrap();
    assert_eq!(snapshot["activeId"], id);
    let saved = s.thread(id).unwrap();
    assert_eq!(saved["status"], "needsReview");
    assert_eq!(saved["nativeId"], "saved");
    assert_eq!(saved["runId"], "running");
    assert_eq!(saved["draft"], draft["text"]);
    assert_eq!(saved["attachments"], draft["attachments"]);
    assert!(s.action("delete", &draft).is_err());
    assert_eq!(s.action("stashes", &draft).unwrap()[0], stash);
    let remove = json!({"threadId":id,"id":stash["id"]});
    s.action("deleteStash", &remove).unwrap();
    assert!(s.action("deleteStash", &remove).is_err());
}

#[test]
fn message_reconciliation_history_cursors_and_fts_are_consistent() {
    let (_dir, mut s, project, t) = setup();
    let id = &t["id"];
    for i in 1..=10 {
        let item = json!({"id":format!("m{i}"),"threadId":id,"role":"assistant","text":format!("Answer{i}")});
        assert_eq!(s.message(&item).unwrap()["seq"], i);
    }
    let mut final_item = json!({"id":"m5","threadId":id,"role":"tool","text":"Feliz cumpleaños","exitCode":0,
        "runId":"abc","attachments":["a.png"]});
    assert_eq!(s.message(&final_item).unwrap()["seq"], 5);
    let second = s
        .action("create", &json!({"projectId":project["id"]}))
        .unwrap();
    let mut wrong = final_item.clone();
    wrong["threadId"] = second["id"].clone();
    assert!(s.message(&wrong).is_err());
    let latest = s
        .action("history", &json!({"threadId":id,"limit":3}))
        .unwrap();
    assert_eq!(latest["messages"][0]["seq"], 8);
    assert_eq!(latest["hasMore"], true);
    let prev = s
        .action("history", &json!({"threadId":id,"before":8,"limit":3}))
        .unwrap();
    final_item["seq"] = 5.into();
    assert_eq!(prev["messages"][0], final_item);
    let update = json!({"threadId":id,"archived":true,"title":"照明"});
    s.action("update", &update).unwrap();
    for _ in 0..2 {
        assert_eq!(
            s.action("search", &json!({"query":"Answer5"})).unwrap(),
            json!([])
        );
        assert_eq!(
            s.action("search", &json!({"query":"照明"})).unwrap()[0]["threadId"],
            *id
        );
        assert_eq!(
            s.action("search", &json!({"query":"日本"})).unwrap()[0]["projectId"],
            project["id"]
        );
        let hits = s.action("search", &json!({"query":"FELIZ cump"})).unwrap();
        assert_eq!(hits[0]["archived"], true);
        assert_eq!(hits[0]["title"], "照明");
        let page = s
            .action(
                "history",
                &json!({"threadId":id,"around":hits[0]["seq"],"limit":3}),
            )
            .unwrap();
        assert_eq!(page["messages"][1], final_item);
        s.action("search", &json!({"query":"\" OR foo --%" }))
            .unwrap();
        s.action("reindex", &Value::Null).unwrap();
    }
    s.action("delete", &update).unwrap();
    assert_eq!(
        s.action("search", &json!({"query":"FELIZ"})).unwrap(),
        json!([])
    );
    assert!(Path::new(project["cwd"].as_str().unwrap()).is_dir());
}

#[test]
fn scratch_promotion_and_relocation_preserve_history_and_permissions() {
    let (dir, mut s, project, t) = setup();
    let path = Path::new(project["cwd"].as_str().unwrap());
    let promoted = s
        .action("project", &json!({"cwd":path.join("."),"name":"Workspace"}))
        .unwrap();
    assert_eq!(promoted["id"], project["id"]);
    assert_eq!(promoted["scratch"], false);
    assert!(s
        .action(
            "create",
            &json!({"projectId":project["id"],"cwd":dir.path()})
        )
        .is_err());
    assert!(s
        .action(
            "create",
            &json!({"projectId":project["id"],"nativeId":"spoof"})
        )
        .is_err());
    s.action("update", &json!({"threadId":t["id"],"readOnly":true}))
        .unwrap();
    let child = s
        .action(
            "createLinked",
            &json!({"parentId":t["id"],"projectId":project["id"],"readOnly":false}),
        )
        .unwrap();
    assert_eq!(child["readOnly"], true);
    let target = dir.path().join("Moved project");
    fs::rename(path, &target).unwrap();
    assert!(s
        .action("create", &json!({"projectId":project["id"]}))
        .is_err());
    let relocated = s
        .action(
            "updateProject",
            &json!({"projectId":project["id"],"cwd":target}),
        )
        .unwrap();
    assert_eq!(
        s.thread(t["id"].as_str().unwrap()).unwrap()["cwd"],
        relocated["cwd"]
    );
    s.action("delete", &json!({"threadId":t["id"]})).unwrap();
    assert!(s
        .action("update", &json!({"threadId":child["id"],"readOnly":false}))
        .is_err());
}

#[test]
fn no_false_save_after_storage_full_or_interrupted_transaction() {
    let (dir, mut s, _, t) = setup();
    let id = t["id"].as_str().unwrap();
    let message = json!({"threadId":id,"id":"reserved","role":"user","text":"saved"});
    s.message(&message).unwrap();
    let pages =
        s.db.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))
            .unwrap();
    s.db.execute_batch(&format!("PRAGMA max_page_count={pages}"))
        .unwrap();
    let mut full = message.clone();
    full["text"] = Value::String("a".repeat(1024 * 1024));
    assert!(s.message(&full).unwrap_err().contains("full"));
    s.db.execute_batch("BEGIN; UPDATE threads SET draft='uncommitted'")
        .unwrap();
    drop(s);
    let mut s = Store::open_profile(dir.path(), false).unwrap();
    assert_eq!(s.thread(id).unwrap()["draft"], "");
    assert_eq!(
        s.action("history", &message).unwrap()["messages"][0]["text"],
        "saved"
    );
    s.db.execute_batch("PRAGMA user_version=99").unwrap();
    drop(s);
    assert!(Store::open_profile(dir.path(), false).is_err());
}

#[test]
fn storage_counts_the_database_and_owned_files_only() {
    let (dir, mut s, project, thread) = setup();
    let source = Path::new(project["cwd"].as_str().unwrap()).join("source.txt");
    fs::write(&source, b"project contents").unwrap();
    let folder = dir.path().join("attachments").join("file-id");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("copy.txt");
    fs::write(&path, b"copied").unwrap();
    let draft = json!({"threadId":thread["id"],"text":"first","attachments":[path]});
    s.action("stash", &draft).unwrap();
    s.action("draft", &draft).unwrap();
    let stored = s.action("storage", &json!({})).unwrap();
    assert_eq!(stored["attachmentBytes"], 6);
    assert_eq!(
        stored["bytes"],
        stored["databaseBytes"].as_u64().unwrap() + 6
    );
    s.action("delete", &draft).unwrap();
    assert!(path.exists());
    assert!(source.exists());
    assert_eq!(s.action("stashes", &draft).unwrap(), json!([]));
    assert!(s.action("snapshot", &json!({})).unwrap()["activeId"].is_null());
}

#[test]
fn benchmark_profile_is_isolated_idempotent_and_paged() {
    let (dir, real, _, thread) = setup();
    let mut s = Store::open_profile(dir.path(), true).unwrap();
    let snapshot = s.action("snapshot", &Value::Null).unwrap();
    assert_eq!(snapshot["projects"].as_array().unwrap().len(), 20);
    assert_eq!(snapshot["threads"].as_array().unwrap().len(), 1000);
    let page = s
        .action("history", &json!({"threadId":snapshot["activeId"]}))
        .unwrap();
    assert_eq!(page["messages"].as_array().unwrap().len(), 50);
    assert_eq!(page["messages"][49]["seq"], 10000);
    let hits = s.action("search", &json!({"query":"startup"})).unwrap();
    assert!(hits.as_array().unwrap().len() <= 65);
    assert!(hits
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["seq"].is_number()));
    drop(s);
    let s = Store::open_profile(dir.path(), true).unwrap();
    assert_eq!(
        s.db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        100000
    );
    assert_eq!(real.thread(thread["id"].as_str().unwrap()).unwrap(), thread);
}
