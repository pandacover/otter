use super::*;
use tempfile::{tempdir, TempDir};

fn setup() -> (TempDir, Store, Value, Value) {
    let dir = tempdir().unwrap();
    let mut store = Store::open_history(dir.path(), false).unwrap();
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
fn timeline_pages_past_folded_tools_without_losing_detail() {
    let (_dir, mut s, _, t) = setup();
    super::super::journal::init(&s.db).unwrap();
    s.db.execute(
        "INSERT INTO runs(id,thread,status,started,ended) VALUES('run',?,'completed',1000,43000)",
        [t["id"].as_str().unwrap()],
    )
    .unwrap();
    for i in 0..182 {
        let role = match i {
            0 => "user",
            181 => "assistant",
            _ => "tool",
        };
        s.message(&json!({"id":i.to_string(),"threadId":t["id"],"runId":"run","role":role,"command":"test","status":"completed","text":"body"})).unwrap();
    }
    let page = s
        .action(
            "history",
            &json!({"threadId":t["id"],"timeline":true,"compactTools":true}),
        )
        .unwrap();
    assert_eq!(page["hasMore"], false);
    assert_eq!(page["messages"].as_array().unwrap().len(), 182);
    assert_eq!(page["messages"][0]["role"], "user");
    assert_eq!(page["messages"][1]["deferred"], true);
    assert_eq!(page["messages"][1]["runStarted"], 1000);
    assert_eq!(page["messages"][1]["runEnded"], 43000);
    assert_eq!(page["messages"][181]["text"], "body");
    let detail = s
        .action("history", &json!({"threadId":t["id"],"around":2,"limit":1}))
        .unwrap();
    assert_eq!(detail["messages"][0]["text"], "body");
    let short = s
        .action(
            "history",
            &json!({"threadId":t["id"],"limit":2,"before":182,"timeline":true,"compactTools":true}),
        )
        .unwrap();
    assert_eq!(short["messages"].as_array().unwrap().len(), 24);
    assert_eq!(short["hasMore"], true);
}

#[test]
fn compact_history_defers_large_command_results_and_keeps_search_and_detail() {
    let (_dir, mut s, _, t) = setup();
    super::super::journal::init(&s.db).unwrap();
    s.db.execute(
        "INSERT INTO runs(id,thread,status) VALUES('run',?,'failed')",
        [t["id"].as_str().unwrap()],
    )
    .unwrap();
    let body = "needle repeated ".repeat(500);
    let saved = s.message(&json!({"id":"tool","threadId":t["id"],"runId":"run","role":"tool","command":"read","text":body,"status":"completed"})).unwrap();
    let page = s
        .action("history", &json!({"threadId":t["id"],"compactTools":true}))
        .unwrap();
    let summary = &page["messages"][0];
    assert_eq!(summary["runStatus"], "failed");
    assert_eq!(summary["deferred"], true);
    assert_eq!(summary["text"], "");
    assert_eq!(summary["command"], "read");
    let full = s
        .action(
            "history",
            &json!({"threadId":t["id"],"around":summary["seq"],"limit":1}),
        )
        .unwrap();
    assert_eq!(full["messages"][0], saved);
    assert_eq!(
        s.action("search", &json!({"query":"needle"})).unwrap()[0]["seq"],
        saved["seq"]
    );
}

#[test]
fn permission_defaults_only_apply_to_new_threads_and_preserve_inherited_restrictions() {
    let (dir, mut s, project, original) = setup();
    let payload = json!({"projectId":project["id"]});
    let id = original["id"].as_str().unwrap();
    // A pre-permission-mode database has no permission or plan keys in extra.
    s.db.execute("UPDATE threads SET extra='{}' WHERE id=?", [id])
        .unwrap();
    s.action("permissionDefault", &json!({"permission":"full"}))
        .unwrap();
    assert_eq!(s.thread(id).unwrap()["permission"], "edits");
    let full = s.action("create", &payload).unwrap();
    assert_eq!(full["permission"], "full");
    s.action(
        "permissionDefault",
        &json!({"permission":"supervised","projectId":project["id"]}),
    )
    .unwrap();
    assert_eq!(
        s.action("create", &payload).unwrap()["permission"],
        "supervised"
    );
    assert!(s
        .action("update", &json!({"threadId":id,"permission":"readOnly"}))
        .is_err());
    s.db.execute("UPDATE threads SET read_only=1 WHERE id=?", [id])
        .unwrap();
    s.action("update", &json!({"threadId":id,"plan":true}))
        .unwrap();
    let child = s
        .action(
            "createLinked",
            &json!({"parentId":id,"projectId":project["id"],"permission":"full"}),
        )
        .unwrap();
    assert_eq!(child["permission"], "supervised");
    assert_eq!(child["readOnly"], true);
    s.action("update", &json!({"threadId":id,"permission":"auto"}))
        .unwrap();
    drop(s);
    let mut s = Store::open_history(dir.path(), false).unwrap();
    let current = s.thread(id).unwrap();
    assert_eq!(current["permission"], "auto");
    assert_eq!(current["plan"], true);
    let defaults = s.snapshot().unwrap()["permissionDefaults"].clone();
    assert_eq!(defaults[""], "full");
    assert_eq!(defaults[project["id"].as_str().unwrap()], "supervised");
    assert!(s
        .action(
            "update",
            &json!({"threadId":child["id"],"permission":"edits"})
        )
        .is_err());
    assert!(s
        .action("update", &json!({"threadId":id,"permission":"unknown"}))
        .is_err());
    s.action(
        "permissionDefault",
        &json!({"projectId":project["id"],"permission":null}),
    )
    .unwrap();
    assert_eq!(s.action("create", &payload).unwrap()["permission"], "full");
}

#[test]
fn empty_tasks_are_distinct_from_threads_with_saved_work() {
    let (_dir, mut store, project, _) = setup();
    let task = store
        .action("create", &json!({"projectId":project["id"]}))
        .unwrap();
    let id = &task["id"];
    let placeholder = |store: &Store| {
        store.snapshot().unwrap()["threads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|thread| thread["id"] == *id)
            .unwrap()["placeholder"]
            .as_bool()
            .unwrap()
    };
    assert!(placeholder(&store));
    let stash = store
        .action("stash", &json!({"threadId":id,"text":"Keep this"}))
        .unwrap();
    assert!(placeholder(&store));
    store
        .action("deleteStash", &json!({"threadId":id,"id":stash["id"]}))
        .unwrap();
    assert!(placeholder(&store));
    store
        .message(&json!({"id":"first","threadId":id,"role":"user","text":"Hello"}))
        .unwrap();
    assert!(!placeholder(&store));
}

#[test]
fn draft_limits_count_utf16_units_and_allow_one_hundred_files() {
    let (dir, mut s, _, thread) = setup();
    let mut draft = json!({"threadId":thread["id"], "text":"🌸".repeat(60_000),
        "attachments":vec![dir.path().join("attachment.png"); 100]});
    s.action("draft", &draft).unwrap();
    draft["text"] = json!("🌸".repeat(60_001));
    assert!(s.action("draft", &draft).is_err());
    draft["text"] = json!("");
    draft["attachments"]
        .as_array_mut()
        .unwrap()
        .push(json!(dir.path().join("last.txt")));
    assert!(s.action("draft", &draft).is_err());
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
    let mut s = Store::open_history(dir.path(), false).unwrap();
    let snapshot = s.action("snapshot", &Value::Null).unwrap();
    assert_eq!(snapshot["activeId"], id);
    let saved = s.thread(id).unwrap();
    assert_eq!(saved["status"], "partial");
    assert_eq!(saved["nativeId"], "saved");
    assert_eq!(saved["runId"], "running");
    assert_eq!(saved["draft"], draft["text"]);
    assert_eq!(saved["attachments"], draft["attachments"]);
    s.action("update", &json!({"threadId":id,"plan":true}))
        .unwrap();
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
    let snapshot = s.action("snapshot", &Value::Null).unwrap();
    assert_eq!(snapshot["threads"][0]["preview"], "Answer10");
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
    s.db.execute(
        "UPDATE threads SET read_only=1 WHERE id=?",
        [t["id"].as_str().unwrap()],
    )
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
        .action(
            "update",
            &json!({"threadId":child["id"],"permission":"edits"})
        )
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
    let mut s = Store::open_history(dir.path(), false).unwrap();
    assert_eq!(s.thread(id).unwrap()["draft"], "");
    assert_eq!(
        s.action("history", &message).unwrap()["messages"][0]["text"],
        "saved"
    );
    s.db.execute_batch("PRAGMA user_version=99").unwrap();
    drop(s);
    assert!(Store::open_history(dir.path(), false).is_err());
}

#[test]
fn deleting_threads_preserves_global_stash_attachments() {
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
    s.action("delete", &draft).unwrap();
    assert!(path.exists());
    assert!(source.exists());
    assert_eq!(s.action("stashes", &draft).unwrap()[0]["text"], "first");
    assert!(s.action("snapshot", &json!({})).unwrap()["activeId"].is_null());
}

#[test]
fn benchmark_history_is_isolated_idempotent_and_paged() {
    let (dir, real, _, thread) = setup();
    let mut s = Store::open_history(dir.path(), true).unwrap();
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
    let s = Store::open_history(dir.path(), true).unwrap();
    assert_eq!(
        s.db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        100000
    );
    assert_eq!(real.thread(thread["id"].as_str().unwrap()).unwrap(), thread);
}

#[test]
fn global_stash_migration_preserves_entries_when_original_thread_is_deleted() {
    let (dir, s, _, thread) = setup();
    s.db.execute_batch(
        "DROP TABLE stashes;
        CREATE TABLE stashes (
          id TEXT PRIMARY KEY NOT NULL,
          thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
          name TEXT NOT NULL, text TEXT NOT NULL,
          attachments TEXT NOT NULL CHECK (json_type(attachments)='array'), created INTEGER NOT NULL
        ) STRICT;
        CREATE INDEX saved ON stashes(thread_id,created DESC);
        PRAGMA user_version=1;",
    )
    .unwrap();
    s.db.execute(
        "INSERT INTO stashes VALUES ('a',?,'Saved draft','hello','[]',1)",
        [thread["id"].as_str().unwrap()],
    )
    .unwrap();
    drop(s);
    let mut migrated = Store::open_history(dir.path(), false).unwrap();
    let params = json!({"threadId":thread["id"]});
    migrated.action("delete", &params).unwrap();
    assert_eq!(
        migrated.action("stashes", &params).unwrap()[0]["text"],
        "hello"
    );
}
