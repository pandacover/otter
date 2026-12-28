use super::*;
use std::time::Duration;

fn local(dir: &Path) -> (Store, String) {
    let mut s = Store::open(dir).unwrap();
    journal::init(&s.db).unwrap();
    let project = s.action("project", &json!({"cwd":dir})).unwrap();
    let t = s
        .action(
            "create",
            &json!({"projectId":project["id"],"readOnly":true}),
        )
        .unwrap();
    (s, key(&t, "id").unwrap())
}

#[test]
fn negotiated_workspace_and_policy_must_match() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let thread = json!({"cwd":a.path(),"readOnly":true});
    let mut session = json!({"cwd":a.path(),"sandbox":{"type":"readOnly"},"approvalsReviewer":"user","approvalPolicy":"on-request"});
    assert!(runs::verify_scope(&session, &thread).is_ok());
    session["cwd"] = json!(b.path());
    assert!(runs::verify_scope(&session, &thread).is_err());
    session["cwd"] = thread["cwd"].clone();
    session["sandbox"]["type"] = json!("workspaceWrite");
    assert!(runs::verify_scope(&session, &thread).is_err());
    session["sandbox"]["type"] = json!("dangerFullAccess");
    assert!(runs::verify_scope(&session, &thread).is_err());
}

#[test]
fn decisions_never_expand() {
    let r = json!({"method":"item/permissions/requestApproval","decisions":["accept","decline"],"params":{"permissions":{"network":{"enabled":true}}}});
    let denial = events::answer_value(
        &r,
        &json!({"decision":"decline","permissions":{"network":{"enabled":true}}}),
    )
    .unwrap();
    assert_eq!(denial, json!({"scope":"turn","permissions":{}}));
    let grant = events::answer_value(&r, &json!({"decision":"accept","scope":"session"})).unwrap();
    assert_eq!(grant["scope"], "turn");
    assert_eq!(grant["permissions"], r["params"]["permissions"]);
    assert!(events::answer_value(&r, &json!({"decision":"acceptForSession"})).is_err());
    let request = json!({"method":"item/tool/requestUserInput","decisions":["submit"],"params":{"questions":[{"id":"q"}]}});
    assert!(events::answer_value(&request, &json!({"decision":"submit","answers":{}})).is_err());
    assert_eq!(
        events::answer_value(
            &request,
            &json!({"decision":"submit","answers":{"q":["ok"]}})
        )
        .unwrap(),
        json!({"answers":{"q":{"answers":["ok"]}}})
    );
}

#[test]
fn speed_stays_with_the_model_and_queued_turn_that_selected_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, id) = local(dir.path());
    let fast = json!({"threadId":id,"model":"a","serviceTier":"priority","text":"queued"});
    store.action("update", &fast).unwrap();
    journal::enqueue(&mut store, &fast, false).unwrap();
    let changed = store
        .action("update", &json!({"threadId":id,"model":"b"}))
        .unwrap();
    assert_eq!(changed["serviceTier"], "default");
    let queued = journal::list(&store.db, Some(&id)).unwrap()[0].clone();
    assert_eq!(queued["serviceTier"], "priority");
    let account = json!({"account":"user","models":[{"model":"a","serviceTiers":[]}]});
    assert!(runs::validate(&queued, &account).is_err());
    journal::reserve(&mut store, &queued, "run", true).unwrap();
    let current = store.thread(&id).unwrap();
    assert_eq!(current["model"], "b");
    assert_eq!(current["serviceTier"], "default");
    assert!(store.action("update", &fast).is_err());
}

#[test]
fn queue_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, t) = local(dir.path());
    let p = json!({"threadId":t,"operationId":"op","text":"original"});
    journal::reserve(&mut s, &p, "run", false).unwrap();
    journal::state(&mut s, &t, "run", Some("native"), "running", None).unwrap();
    assert!(journal::reserve(&mut s, &p, "retry", false).is_err());
    for name in ["first", "second"] {
        journal::enqueue(&mut s, &json!({"threadId":t,"text":name}), false).unwrap();
    }
    let id = journal::list(&s.db, None).unwrap()[1]["id"].clone();
    journal::edit(&mut s, &json!({"threadId":t,"id":id,"op":"up"})).unwrap();
    journal::edit(
        &mut s,
        &json!({"threadId":t,"id":id,"op":"edit","text":"updated"}),
    )
    .unwrap();
    assert_eq!(journal::list(&s.db, None).unwrap()[0]["text"], "updated");
    drop(s);
    let mut s = Store::open(dir.path()).unwrap();
    journal::init(&s.db).unwrap();
    assert_eq!(s.thread(&t).unwrap()["status"], "needsReview");
    assert_eq!(s.thread(&t).unwrap()["title"], "original");
    assert_eq!(journal::list(&s.db, None).unwrap()[0]["paused"], true);
    journal::state(&mut s, &t, "run", Some("native"), "completed", None).unwrap();
    assert!(journal::state(&mut s, &t, "run", Some("native"), "failed", None).is_err());
}

#[test]
fn resume_uses_unsent_input_only_before_dispatch_and_consumes_one_interruption() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, t) = local(dir.path());
    let request = json!({"threadId":t,"text":"apply once","attachments":["file"]});
    journal::reserve(&mut s, &request, "first", false).unwrap();
    journal::state(&mut s, &t, "first", None, "stopped", None).unwrap();
    let thread = s.thread(&t).unwrap();
    let unsent = journal::continuation(&s.db, &thread, "first").unwrap();
    assert_eq!(unsent["text"], request["text"]);
    assert_eq!(unsent["attachments"], request["attachments"]);

    journal::reserve(&mut s, &unsent, "second", false).unwrap();
    s.db.execute("UPDATE runs SET dispatched=1 WHERE id='second'", [])
        .unwrap();
    journal::state(&mut s, &t, "second", Some("turn"), "needsReview", None).unwrap();
    assert!(journal::continuation(&s.db, &s.thread(&t).unwrap(), "second").is_err());
    journal::state(&mut s, &t, "second", None, "stopped", None).unwrap();
    let mut thread = s.thread(&t).unwrap();
    thread["nativeId"] = json!("original");
    assert!(journal::continuation(&s.db, &thread, "first").is_err());
    let next = journal::continuation(&s.db, &thread, "second").unwrap();
    assert_ne!(next["text"], request["text"]);
    assert!(next["attachments"].is_null());
    journal::reserve(&mut s, &next, "third", false).unwrap();
    assert!(journal::reserve(&mut s, &next, "duplicate", false).is_err());
}

#[test]
fn checkpoint_completion_retains_queue_and_protects_the_next_run() {
    for mode in ["success", "error", "restart"] {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, t) = local(dir.path());
        let p = json!({"threadId":t,"operationId":"op","text":"first"});
        journal::reserve(&mut s, &p, "r", false).unwrap();
        journal::save_state(&mut s, &t, "r", Some("turn"), "completed", None, true).unwrap();
        let thread = s.thread(&t).unwrap();
        assert_eq!(thread["status"], "completed");
        assert_eq!(thread["checkpointPending"], true);
        assert!(s.action("delete", &p).is_err());
        assert!(s
            .action("update", &json!({"threadId":t,"archived":true}))
            .is_err());
        let next = json!({"threadId":t,"operationId":"followup","text":"second"});
        journal::enqueue(&mut s, &next, false).unwrap();
        let message = journal::list(&s.db, Some(&t)).unwrap()[0].clone();
        assert!(journal::reserve(&mut s, &message, "premature", true).is_err());
        assert!(journal::settle_checkpoint(&mut s, &t, "other", None).is_err());
        if mode == "restart" {
            drop(s);
            s = Store::open(dir.path()).unwrap();
            journal::init(&s.db).unwrap();
        } else {
            journal::settle_checkpoint(&mut s, &t, "r", (mode == "error").then_some("disk full"))
                .unwrap();
        }
        let thread = s.thread(&t).unwrap();
        assert_eq!(thread["status"], "completed");
        assert!(thread["checkpointPending"].is_null());
        assert_eq!(thread["checkpointError"].is_string(), mode != "success");
        let queue = journal::list(&s.db, Some(&t)).unwrap();
        assert_eq!(queue[0]["paused"], mode != "success");
        assert_eq!(queue[0]["text"], "second");
        if mode == "success" {
            journal::reserve(&mut s, &message, "next", true).unwrap();
            assert!(journal::settle_checkpoint(&mut s, &t, "r", Some("late")).is_err());
            assert_eq!(s.thread(&t).unwrap()["runId"], "next");
        }
    }
}

#[test]
fn terminal_and_recovered_runs_retire_stale_tool_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, thread) = local(dir.path());
    let p = json!({"threadId":thread,"text":"check","operationId":"check"});
    journal::reserve(&mut store, &p, "run", false).unwrap();
    let item = json!({"threadId":thread,"id":"run:tool","runId":"run","role":"tool","text":"partial output","status":"inProgress","pending":true});
    store.message(&item).unwrap();
    journal::state(&mut store, &thread, "run", Some("turn"), "stopped", None).unwrap();
    let history = store.action("history", &p).unwrap();
    assert_eq!(history["messages"][1]["status"], "interrupted");
    assert_eq!(history["messages"][1]["pending"], false);
    store.message(&item).unwrap();
    journal::init(&store.db).unwrap();
    let history = store.action("history", &p).unwrap();
    assert_eq!(history["messages"][1]["status"], "interrupted");
    assert_eq!(history["messages"][1]["text"], "partial output");
}
#[test]
fn videos_are_validated_copied_and_sent_by_private_path() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = local(dir.path());
    let mp4 = b"\0\0\0\x18ftypisom";
    let file = dir.path().join("Screen Recording.MP4");
    let attach = json!({"path":file});
    std::fs::write(&file, b"not a video!").unwrap();
    assert!(attachments::add(&mut s, dir.path(), &attach).is_err());
    std::fs::write(&file, mp4).unwrap();
    let resize = |len| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(len)
            .unwrap()
    };
    resize(256 * 1024 * 1024 + 1);
    assert!(attachments::add(&mut s, dir.path(), &attach).is_err());
    resize(9 * 1024 * 1024);
    let saved = attachments::add(&mut s, dir.path(), &attach).unwrap();
    let path = saved["path"].as_str().unwrap();
    assert_ne!(path, file.to_str().unwrap());
    assert_eq!(attachments::preview(&s, &saved).unwrap()["video"], path);
    let send = json!({"text":"Watch this", "attachments":[path]});
    let input = attachments::input(&s, &send).unwrap();
    assert_eq!(
        input[1],
        json!({"type":"text","text":format!("Attached video (local file): {path}")})
    );
    std::fs::write(&file, mp4).unwrap();
    assert!(attachments::input(&s, &send).is_err());
    std::fs::write(path, mp4).unwrap();
    assert!(attachments::preview(&s, &saved).is_err());
    assert!(attachments::input(&s, &send).is_err());
    let mut paste = json!({"videoName":"clip.webm","data":format!("data:video/webm;base64,{}", STANDARD.encode(b"\x1a\x45\xdf\xa3webmdata"))});
    let clip = attachments::add(&mut s, dir.path(), &paste).unwrap();
    assert!(attachments::input(&s, &json!({"attachments":[clip["path"]]})).is_ok());
    paste["videoName"] = json!("../escaped.webm");
    assert!(attachments::add(&mut s, dir.path(), &paste).is_err());
}

#[test]
fn immutable_attachment_validation() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, t) = local(dir.path());
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    let saved = attachments::add(&mut s, dir.path(), &json!({"path":file})).unwrap();
    let p = json!({"threadId":t,"attachments":[saved["path"]]});
    assert!(attachments::input(&s, &p).is_ok());
    assert_eq!(attachments::preview(&s, &saved).unwrap()["text"], "hello");
    std::fs::write(&file, "changed").unwrap();
    assert!(attachments::input(&s, &p).is_err());
    assert!(attachments::preview(&s, &json!({"path":file})).is_err());
    s.action(
        "draft",
        &json!({"threadId":t,"text":"","attachments":p["attachments"]}),
    )
    .unwrap();
    s.db.execute("UPDATE files SET at=0", []).unwrap();
    assert_eq!(
        attachments::cleanup(&mut s, dir.path()).unwrap()["removed"],
        0
    );
    s.action("delete", &json!({"threadId":t})).unwrap();
    assert_eq!(
        attachments::cleanup(&mut s, dir.path()).unwrap()["removed"],
        1
    );
    assert!(file.is_file());
}

const FIXTURE: &str = r#"
$ErrorActionPreference='Stop'
function Write-Frame($v){[Console]::WriteLine(($v | ConvertTo-Json -Depth 20 -Compress))}
$turn=0
:frames while ($raw=[Console]::ReadLine()){
    $r=$raw|ConvertFrom-Json
    switch ($r.method) {
        'initialize' {$result=@{userAgent='zero/0.179.0 (Windows)'}}
        'initialized' {continue frames}
        'account/read' {$result=@{account=@{type='apiKey'}}}
        'model/list' {$result=@{data=@(@{model='m';isDefault=$true;serviceTiers=@(@{id='priority';name='Fast'})})}}
        'account/rateLimits/read' {$result=@{}}
        'configRequirements/read' {$result=@{requirements=$null}}
        'collaborationMode/list' {$result=@{data=@()}}
        'thread/start' {$result=@{thread=@{id='n'};cwd=$r.params.cwd;approvalPolicy='on-request';approvalsReviewer='user';sandbox=@{type='readOnly'}}}
        'thread/resume' {if($r.params.threadId -ne 'n'){exit 4};$result=@{thread=@{id='n'};cwd=$r.params.cwd;approvalPolicy='on-request';approvalsReviewer='user';sandbox=@{type='readOnly'}}}
        'thread/goal/set' {
            if ($r.params.origin -ne 'user'){exit 7}
            $goal=@{objective='Check docs';tokenBudget=200;tokensUsed=0;status=$r.params.status;threadId='n'}
            if($r.params.status -eq 'active'){
                if($r.params.tokenBudget -ne 200){exit 8}
                Write-Frame @{id=$r.id;result=@{goal=$goal}}
                Write-Frame @{method='turn/started';params=@{threadId='n';turn=@{id='goal-turn'}}}
                Write-Frame @{id=15;method='item/fileChange/requestApproval';params=@{threadId='n';turnId='goal-turn';itemId='file'}}
                $denied=[Console]::ReadLine()|ConvertFrom-Json
                if ($denied.id -ne 15 -or !$denied.error){exit 12}
                continue frames
            }
            $result=@{goal=$goal}
        }
        'turn/interrupt' {
            if($r.params.turnId -ne 'goal-turn'){exit 10}
            Write-Frame @{id=$r.id;result=@{}}
            Write-Frame @{method='turn/completed';params=@{threadId='n';turn=@{id='goal-turn';status='interrupted'}}}
            continue frames
        }
        'thread/turns/list' {
            $result=@{data=@(@{id='idle';status='completed';items=@(@{id='saved';type='agentMessage';text='Recovered'})},@{id='closed';status='interrupted';items=@()})}
        }
        'turn/start' {
            $turn++
            if($turn -eq 1 -and $r.params.serviceTierForTurn -ne 'priority'){exit 16}
            if($turn -eq 2 -and $r.params.serviceTierForTurn -ne 'default'){exit 17}
            if($turn -eq 3){exit 9}
            if($turn -eq 2){
                if($r.params.threadId -ne 'n' -or $r.params.input[0].text -notlike 'Continue the interrupted*'){exit 13}
                Write-Frame @{id=$r.id;result=@{turn=@{id='idle'}}}
                Write-Frame @{method='turn/started';params=@{threadId='n';turn=@{id='idle'}}}
                Write-Frame @{method='thread/status/changed';params=@{threadId='n';status=@{type='idle'}}}
                continue frames
            }
            Write-Frame @{id=$r.id;result=@{turn=@{id='x'}}}
            Write-Frame @{method='turn/started';params=@{threadId='n';turn=@{id='x'}}}
            Write-Frame @{id=10;method='item/commandExecution/requestApproval';params=@{threadId='other';turnId='x';command='echo ignored'}}
            $other=[Console]::ReadLine()|ConvertFrom-Json
            if ($other.id -ne 10 -or !$other.error){exit 14}
            Write-Frame @{id=11;method='item/commandExecution/requestApproval';params=@{threadId='n';turnId='x';itemId='11';command='echo ok'}}
            Write-Frame @{method='thread/started';params=@{thread=@{id='child';parentThreadId='n';agentNickname='Scout'}}}
            Write-Frame @{method='turn/started';params=@{threadId='child';turn=@{id='child-turn'}}}
            Write-Frame @{id=12;method='item/commandExecution/requestApproval';params=@{threadId='child';turnId='child-turn';itemId='12';command='echo child'}}
            foreach($id in 11,12){
                $answer=[Console]::ReadLine()|ConvertFrom-Json
                if($answer.result.decision -ne 'decline'){exit 5}
            }
            Write-Frame @{method='item/started';params=@{threadId='n';turnId='x';item=@{id='a';type='agentMessage';text=''}}}
            Write-Frame @{method='item/agentMessage/delta';params=@{threadId='n';turnId='x';itemId='a';delta='hel'}}
            Write-Frame @{method='item/completed';params=@{threadId='n';turnId='x';item=@{id='a';type='agentMessage';text='hello'}}}
            Write-Frame @{method='turn/completed';params=@{threadId='n';turn=@{id='x';status='completed'}}}
            continue frames
        }
        default {exit 6}
    }
    Write-Frame @{id=$r.id;result=$result}
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn supervised_run_approval_and_uncertain_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, t) = local(dir.path());
    let (writer, mut jobs) = mpsc::channel::<Job>(32);
    let (tx, mut events) = mpsc::channel(32);
    let (advance, _) = mpsc::unbounded_channel();
    let e: &'static Engine = Box::leak(Box::new(Engine {
        app: None,
        dir: dir.path().into(),
        writer,
        open_error: OnceLock::new(),
        client: Client::with_fixture(tx, FIXTURE),
        suggestions: Default::default(),
        bindings: Default::default(),
        identity: Mutex::new(json!({})),
        connection: Mutex::new(()),
        generation: AtomicU64::new(0),
        live: Mutex::new(HashMap::new()),
        count: AtomicUsize::new(0),
        reserved: AtomicUsize::new(0),
        seq: AtomicU64::new(0),
        advance,
    }));
    let writer = tokio::spawn(async move {
        while let Some(job) = jobs.recv().await {
            job(&mut store)
        }
    });
    let pump = tokio::spawn(async move {
        while let Some(msg) = events.recv().await {
            e.event(msg).await.unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        e.send(
            json!({"threadId":t,"text":"hello","operationId":"a","serviceTier":"priority"}),
            false,
        )
        .await
        .unwrap();
        let requests = loop {
            let v = e.snapshot().await.unwrap();
            if v["requests"].as_array().unwrap().len() == 2 {
                break v["requests"].clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let child = requests
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["agent"]["id"] == "child")
            .unwrap();
        assert_eq!(child["agent"]["name"], "Scout");
        assert_eq!(child["threadId"], t);
        for r in requests.as_array().unwrap() {
            let mut p = json!({"threadId":t,"requestId":r["requestId"],"decision":"accept"});
            assert!(e.answer(p.clone()).await.is_err());
            p["decision"] = json!("decline");
            e.answer(p.clone()).await.unwrap();
            assert!(e.answer(p).await.is_err());
        }
        while e.count.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        assert_eq!(e.thread(&t).await.unwrap()["status"], "completed");
        let history = e.store("history", json!({"threadId":t})).await.unwrap();
        assert_eq!(history["messages"].as_array().unwrap().len(), 2);
        assert_eq!(history["messages"][1]["text"], "hello");
        assert_eq!(e.thread(&t).await.unwrap()["serviceTier"], "priority");
        e.store("update", json!({"threadId":t,"serviceTier":"default"}))
            .await
            .unwrap();
        let goal = e
            .control(
                "goal",
                json!({"threadId":t,"op":"set","objective":"Check docs","tokenBudget":200}),
            )
            .await
            .unwrap();
        assert_eq!(goal["status"], "active");
        let pending = loop {
            let v = e.snapshot().await.unwrap();
            if !v["requests"][0].is_null() {
                break v["requests"][0].clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        e.send(
            json!({"threadId":t,"mode":"queue","text":"keep paused"}),
            false,
        )
        .await
        .unwrap();
        e.stop(json!({"threadId":t})).await.unwrap();
        while e.count.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        assert_eq!(e.thread(&t).await.unwrap()["status"], "stopped");
        assert_eq!(e.thread(&t).await.unwrap()["goal"]["status"], "paused");
        assert_eq!(e.snapshot().await.unwrap()["queue"][0]["paused"], true);
        assert!(e
            .answer(json!({"requestId":pending["requestId"],"threadId":t,"decision":"decline"}))
            .await
            .is_err());
        // Simulate a restart with an accepted turn and no final event. Only
        // the matching interrupted turn can start one continuation.
        let id = t.clone();
        e.db(move |s| {
            journal::reserve(
                s,
                &json!({"threadId":id,"text":"before shutdown"}),
                "lost",
                false,
            )?;
            s.db.execute("UPDATE runs SET dispatched=1 WHERE id='lost'", [])
                .msg()?;
            journal::state(s, &id, "lost", Some("closed"), "needsReview", None)
        })
        .await
        .unwrap();
        let resume = json!({"threadId":t,"runId":"lost"});
        e.control("resumeTurn", resume.clone()).await.unwrap();
        assert!(e.control("resumeTurn", resume).await.is_err());
        assert_eq!(e.snapshot().await.unwrap()["queue"][0]["paused"], true);
        while e.count.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        assert_eq!(e.thread(&t).await.unwrap()["status"], "completed");
        let history = e
            .store("history", json!({"threadId":t,"limit":1}))
            .await
            .unwrap();
        assert_eq!(history["messages"][0]["text"], "Recovered");
        let p = json!({"threadId":t,"text":"lose contact","operationId":"b"});
        assert!(e.send(p.clone(), false).await.is_err());
        while e.count.load(Ordering::Acquire) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await
        }
        assert_eq!(e.thread(&t).await.unwrap()["status"], "needsReview");
        assert!(e.send(p, false).await.is_err());
        assert_eq!(
            e.store("runs", json!({"threadId":t}))
                .await
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            5
        );
    })
    .await
    .unwrap();
    e.client.shutdown();
    writer.abort();
    pump.abort();
    let _ = writer.await;
}

#[test]
fn archive_pauses_followups_and_requires_explicit_resume() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, t) = local(dir.path());
    let archive = json!({"threadId":t,"archived":true});
    journal::reserve(&mut s, &json!({"threadId":t,"text":"run"}), "r", false).unwrap();
    assert!(s.action("update", &archive).is_err());
    journal::enqueue(&mut s, &json!({"threadId":t,"text":"pending"}), false).unwrap();
    journal::state(&mut s, &t, "r", Some("turn1"), "completed", None).unwrap();
    s.action("update", &archive).unwrap();
    let resume = json!({"threadId":t,"op":"resume"});
    assert!(journal::edit(&mut s, &resume).is_err());
    s.action("update", &json!({"threadId":t,"archived":false}))
        .unwrap();
    assert_eq!(journal::list(&s.db, Some(&t)).unwrap()[0]["paused"], true);
    journal::edit(&mut s, &resume).unwrap();
    assert_eq!(journal::list(&s.db, Some(&t)).unwrap()[0]["paused"], false);
}

#[test]
fn steering_consumes_the_saved_queue_item_exactly_once_and_keeps_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, t) = local(dir.path());
    let cwd = s.thread(&t).unwrap()["cwd"].clone();
    journal::enqueue(
        &mut s,
        &json!({"threadId":t,"text":"first","cwd":cwd,"attachments":[],"readOnly":true}),
        true,
    )
    .unwrap();
    let id = journal::list(&s.db, None).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let replace = json!({"threadId":t,"id":id,"op":"replace","originalText":"first","originalAttachments":[],
        "attachments":[],"text":"revised","model":"m","effort":"high","serviceTier":"priority"});
    journal::edit(&mut s, &replace).unwrap();
    assert!(journal::edit(&mut s, &replace).is_err());
    let (input, body) = journal::take_for_steer(&mut s, &t, &id, "token", "r").unwrap();
    assert_eq!(input[0]["text"], "revised");
    assert_eq!(body["effort"], "high");
    assert_eq!(body["serviceTier"], "priority");
    assert!(journal::take_for_steer(&mut s, &t, &id, "duplicate", "r").is_err());
    assert!(journal::list(&s.db, None)
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
    let msg = s.action("history", &json!({"threadId":t})).unwrap();
    assert_eq!(msg["messages"][0]["status"], "unconfirmed");
}
