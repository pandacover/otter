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
        'model/list' {$result=@{data=@()}}
        'account/rateLimits/read' {$result=@{}}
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
            $result=@{data=@(@{id='idle';status='completed';items=@(@{id='saved';type='agentMessage';text='Recovered'})})}
        }
        'turn/start' {
            $turn++
            if($turn -eq 3){exit 9}
            if($turn -eq 2){
                Write-Frame @{id=$r.id;result=@{turn=@{id='idle'}}}
                Write-Frame @{method='turn/started';params=@{threadId='n';turn=@{id='idle'}}}
                Write-Frame @{method='thread/status/changed';params=@{threadId='n';status=@{type='idle'}}}
                continue frames
            }
            Write-Frame @{id=$r.id;result=@{turn=@{id='x'}}}
            Write-Frame @{method='turn/started';params=@{threadId='n';turn=@{id='x'}}}
            foreach($id in 11,12){
                Write-Frame @{id=$id;method='item/commandExecution/requestApproval';params=@{threadId='n';turnId='x';itemId="$id";command='echo ok'}}
            }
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
        identity: Mutex::new(json!({})),
        connection: Mutex::new(()),
        generation: AtomicU64::new(0),
        live: Mutex::new(HashMap::new()),
        count: AtomicUsize::new(0),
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
            json!({"threadId":t,"text":"hello","operationId":"a"}),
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
        e.send(
            json!({"threadId":t,"text":"missing final","operationId":"idle"}),
            false,
        )
        .await
        .unwrap();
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
            4
        );
    })
    .await
    .unwrap();
    e.client.shutdown();
    writer.abort();
    pump.abort();
    let _ = writer.await;
}
