use super::*;

#[test]
fn parallel_batches_commit_atomically_and_retries_keep_the_same_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    journal::init(&s.db).unwrap();
    let project = s.action("project", &json!({"cwd":dir.path()})).unwrap();
    let parent = s
        .action("create", &json!({"projectId":project["id"]}))
        .unwrap();
    let owner = key(&parent, "id").unwrap();
    let mut batch = json!({"action":"create_threads","requestId":"study",
        "threads":(0..20).map(|i|json!({"title":format!("Study {i}"),"brief":"Review changes."})).collect::<Vec<_>>()});
    batch["threads"][19]["brief"] = json!("");
    assert!(submit(&mut s, &owner, &batch, true).is_err());
    assert!(directory(&s, &owner, &json!({})).unwrap().0.is_empty());

    batch["threads"][19]["brief"] = json!("Check the summary.");
    let first = submit(&mut s, &owner, &batch, true).unwrap();
    let ids: Vec<_> = first["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].clone())
        .collect();
    assert_eq!(ids.len(), 20);
    assert_eq!(submit(&mut s, &owner, &batch, true).unwrap(), first);
    batch["threads"].as_array_mut().unwrap().pop();
    assert!(submit(&mut s, &owner, &batch, true).is_err());
    let review = json!({"action":"create_threads","requestId":"review",
        "threads":[{"title":"Review","brief":"Combine findings.","after":ids}]});
    let second = submit(&mut s, &owner, &review, true).unwrap();
    assert!(prepare(&s, &key(&second["jobs"][0], "id").unwrap())
        .unwrap()
        .is_null());
    assert_eq!(
        board(&s, &owner, None).unwrap()["jobs"]
            .as_array()
            .unwrap()
            .len(),
        21
    );
    batch["threads"] = json!(vec![batch["threads"][0].clone(); 21]);
    batch["requestId"] = json!("oversized");
    assert!(submit(&mut s, &owner, &batch, true).is_err());
}

#[test]
fn dispatch_survives_restart_without_replaying_or_bypassing_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    journal::init(&s.db).unwrap();
    let project = s.action("project", &json!({"cwd":dir.path()})).unwrap();
    let parent = s
        .action(
            "create",
            &json!({"projectId":project["id"],"readOnly":true}),
        )
        .unwrap();
    let owner = key(&parent, "id").unwrap();
    let a = json!({"action":"delegate","requestId":"one","title":"Investigate","brief":"Check regressions."});
    let first = submit(&mut s, &owner, &a, true).unwrap();
    assert_eq!(submit(&mut s, &owner, &a, true).unwrap(), first);
    assert_eq!(first["permission"], "readOnly");
    let child = key(&first, "threadId").unwrap();
    assert_eq!(s.thread(&child).unwrap()["parentId"], owner);
    assert_eq!(s.action("snapshot", &json!({})).unwrap()["activeId"], owner);
    let second = submit(
        &mut s,
        &owner,
        &json!({"action":"delegate","requestId":"two","title":"Verify",
        "brief":"Independently check results.","after":[first["id"]]}),
        true,
    )
    .unwrap();
    let id = key(&first, "id").unwrap();
    let next = key(&second, "id").unwrap();
    assert!(prepare(&s, &next).unwrap().is_null());
    let mut msg = prepare(&s, &id).unwrap();
    msg["teamJob"] = json!(id);
    journal::reserve(&mut s, &msg, "run", false).unwrap();
    drop(s);

    let mut s = Store::open(dir.path()).unwrap();
    journal::init(&s.db).unwrap();
    assert!(paused(&s.db, &owner).unwrap());
    assert_eq!(
        view(&s, &owner, &id, false).unwrap()["status"],
        "needsReview"
    );
    s.db.execute("DELETE FROM team_paused", []).unwrap();
    assert!(prepare(&s, &id).unwrap().is_null());
    assert!(prepare(&s, &next).is_err());
    s.message(&json!({"threadId":child,"runId":"run","id":"reply","role":"assistant","text":"Found the failing case."})).unwrap();
    journal::state(&mut s, &child, "run", None, "completed", None).unwrap();
    assert!(prepare(&s, &next).unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("Found the failing case."));
    s.db.execute("UPDATE threads SET archived=1 WHERE id=?", [&child])
        .unwrap();
    assert!(prepare(&s, &next).is_err());
    assert_eq!(view(&s, &owner, &id, true).unwrap()["status"], "completed");
}

#[test]
fn unrelated_projects_are_mutually_visible_without_grants_and_dispatch_rechecks_policy() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    journal::init(&s.db).unwrap();
    let mut create = |name: &str| {
        let project = s
            .action("project", &json!({"scratch":true, "name":name}))
            .unwrap();
        let thread = s
            .action("create", &json!({"projectId":project["id"]}))
            .unwrap();
        key(&thread, "id").unwrap()
    };
    let a = create("Studio");
    let b = create("Assets");
    let c = create("Retired");
    s.db.execute(
        "UPDATE threads SET archived=1,draft='private' WHERE id=?",
        [&c],
    )
    .unwrap();
    s.message(&json!({"threadId":c,"id":"note","role":"user","text":"old reference"}))
        .unwrap();
    let page = board(&s, &a, Some(&json!({"limit":1}))).unwrap();
    assert_eq!(page["targets"][0]["id"], c);
    assert_eq!(page["targets"][0]["archived"], true);
    assert!(!page.to_string().contains("private"));
    let next = board(&s, &a, Some(&json!({"before":page["nextBefore"]}))).unwrap();
    assert_eq!(next["targets"].as_array().unwrap().len(), 1);
    assert_eq!(next["targets"][0]["id"], b);
    assert_eq!(
        directory(&s, &b, &json!({"query":"studio"})).unwrap().0[0]["id"],
        a
    );
    assert_eq!(
        reports::read(&s, &c, &json!({})).unwrap()["messages"][0]["text"],
        "old reference"
    );
    assert!(check_steer(&s, &a, &c).is_err());
    assert!(check_steer(&s, &b, &a).is_ok());
    let p = json!({"action":"send","targetId":b,"brief":"Update docs","paths":["docs/notes.md"],"requestId":"write"});
    let job = submit(&mut s, &a, &p, true).unwrap();
    let id = key(&job, "id").unwrap();
    assert_eq!(prepare(&s, &id).unwrap()["threadId"], b);
    s.db.execute("UPDATE threads SET read_only=1 WHERE id=?", [&a])
        .unwrap();
    assert!(prepare(&s, &id).is_err());
    assert!(check_steer(&s, &a, &b).is_err());
}
