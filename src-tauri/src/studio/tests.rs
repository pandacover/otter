use super::*;

pub(super) static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn glb(data: &str) -> Vec<u8> {
    let mut bytes = b"glTF\x02\0\0\0".to_vec();
    bytes.extend_from_slice(&(20 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"JSON");
    bytes.extend_from_slice(data.as_bytes());
    bytes
}

#[test]
fn embedded_resources_only() {
    let mut bytes = glb(r#"{"images":[{"uri":"data:image/png;base64,Zg=="}],"buffers":[{}]}"#);
    assets::validate(&bytes).unwrap();
    bytes.pop();
    assert!(assets::validate(&bytes).is_err());
    assert!(assets::validate(&glb(r#"{"images":[{"uri":"file:///D:/secret.png"}]}"#)).is_err());
    assert!(assets::validate(&glb(r#"{"buffers":[{"uri":"../model.bin"}]}"#)).is_err());
}

#[test]
fn save_never_replaces_existing_data() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("source");
    let target = dir.path().join("export.blend");
    fs::write(&src, b"first").unwrap();
    assets::save(&src, &target).unwrap();
    fs::write(&src, b"second").unwrap();
    assert!(assets::save(&src, &target).is_err());
    assert_eq!(fs::read(target).unwrap(), b"first");
}

#[tokio::test]
async fn renewal_advances_the_timestamp_blender_checks() {
    let _guard = SERIAL.lock().await;
    let owner = "lease-test";
    call(owner, json!({"op":"attach"})).await.unwrap();
    let link = ACTIVE.lock().unwrap().clone().unwrap();
    let path = link.path("lease");
    for _ in 0..2 {
        let old = SystemTime::now() - Duration::from_secs(120);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        link.renew_lease().await.unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        assert!(modified > old + Duration::from_secs(90));
    }
    call(owner, json!({"op":"disconnect"})).await.unwrap();
}

#[tokio::test]
#[ignore = "requires Blender and waits past the 90-second bridge timeout"]
async fn idle_link_stays_online() {
    let _guard = SERIAL.lock().await;
    let owner = "idle-test";
    let source = std::env::var_os("ZERO_STUDIO_TEST_BLEND").map(PathBuf::from);
    start(owner, "background", source, None).unwrap();
    let start = Instant::now();
    let state = loop {
        let current = call(owner, json!({"op":"status"})).await.unwrap();
        if current["phase"] == "online" {
            break current;
        }
        assert!(current["phase"] == "starting" && start.elapsed() < Duration::from_secs(40));
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    println!("Leaving {} idle with no Studio polling", state["file"]);
    tokio::time::sleep(Duration::from_secs(105)).await;
    let sync = json!({"op":"sync","session":state["session"],"ticket":state["ticket"],
        "file":state["file"],"scene":state["scene"]});
    let updated = call(owner, sync).await.unwrap();
    assert_eq!(updated["ticket"], state["ticket"]);
    assert!(!updated["snapshot"].as_str().unwrap().is_empty());
    call(owner, json!({"op":"disconnect"})).await.unwrap();
}

#[tokio::test]
async fn task_binding_and_status_cache() {
    let _guard = SERIAL.lock().await;
    let pair = call("one", json!({"op":"attach"})).await.unwrap();
    assert!(linked("one"));
    assert!(!linked("two"));
    assert_eq!(
        call("two", json!({"op":"status"})).await.unwrap(),
        json!({"phase":"occupied","threadId":"one"})
    );
    assert!(call("two", json!({"op":"disconnect"})).await.is_err());
    assert!(call("one", json!({"op":"sync","session":"stale"}))
        .await
        .is_err());
    assert!(call("one", json!({"op":"run","session":pair["session"]}))
        .await
        .is_err());
    let link = ACTIVE.lock().unwrap().clone().unwrap();
    let state = link.path("state.json");
    fs::write(&state, br#"{"ticket":"a","snapshot":"1","objects":[]}"#).unwrap();
    let first = call("one", json!({"op":"status"})).await.unwrap();
    assert_eq!(first["collab"]["live"], true);
    assert_eq!(
        first["collab"]["epoch"],
        fs::read_to_string(link.path("grant")).unwrap()
    );
    let poll = json!({"op":"status","revision":first["revision"]});
    assert_eq!(
        call("one", poll.clone()).await.unwrap()["phase"],
        "unchanged"
    );
    fs::write(&state, br#"{"ticket":"a","snapshot":"2","objects":[{}]}"#).unwrap();
    assert_eq!(call("one", poll).await.unwrap()["snapshot"], "2");
    let share = json!({"op":"collab","session":link.id,"ticket":"a","live":true,
        "guests":["two"],"protected":[7],"epoch":first["collab"]["epoch"],
        "assignments":[{"task":"two","role":"Animator","objects":[9]}]});
    let shared = call("one", share.clone()).await.unwrap();
    // Polling clients may miss notifications or join late. A patch is valid
    // against its exact base only, and presence never resends the catalog.
    let mut details = json!({"op":"details","ticket":"a","name":"Cube","uid":7});
    drop(link.authorize("two", &mut details).unwrap());
    let delta = call("one", json!({"op":"status","revision":shared["revision"]}))
        .await
        .unwrap();
    assert_eq!(delta["phase"], "patch");
    assert!(delta.get("objects").is_none());
    assert_eq!(delta["collab"]["presence"][0]["actor"], "two");
    fs::write(
        &state,
        br#"{"ticket":"a","snapshot":"2","objects":[{}],"frame":4}"#,
    )
    .unwrap();
    let frame = call("two", json!({"op":"status","revision":delta["revision"]}))
        .await
        .unwrap();
    assert_eq!(frame["rows"], json!([]));
    assert_eq!(frame["fields"]["frame"], 4);
    assert_eq!(frame["guest"], true);
    let late = call("one", json!({"op":"status","revision":first["revision"]}))
        .await
        .unwrap();
    assert_eq!(late["objects"], json!([{}]));
    assert!(linked("two"));
    assert_eq!(
        call("two", json!({"op":"status"})).await.unwrap()["guest"],
        true
    );
    assert!(call("two", json!({"op":"edit","session":link.id}))
        .await
        .is_err());
    let mut edit = json!({"op":"edit","session":link.id,"ticket":"a",
        "epoch":shared["collab"]["epoch"],"uid":7});
    assert!(agent("two", edit.clone())
        .await
        .unwrap_err()
        .contains("protected"));
    // Legacy guest scopes do not block the owner or whole-scene Python.
    drop(link.authorize("one", &mut edit).unwrap());
    let mut python = json!({"op":"python","session":link.id,"ticket":"a",
        "epoch":shared["collab"]["epoch"]});
    drop(link.authorize("one", &mut python).unwrap());
    assert!(agent("one", python)
        .await
        .unwrap_err()
        .contains("full-access owner"));
    assert!(call("two", share.clone()).await.is_err());
    assert!(call("one", share.clone()).await.is_err()); // stale owner controls
    let mut paused = share;
    paused["live"] = json!(false);
    paused["epoch"] = shared["collab"]["epoch"].clone();
    let hold = link.pending.lock().unwrap();
    let paused = link.configure(paused).unwrap(); // also while a request is in flight
    drop(hold);
    assert_eq!(paused["collab"]["live"], false);
    assert_eq!(fs::read_to_string(link.path("grant")).unwrap(), "");
    edit["uid"] = json!(8);
    assert!(agent("two", edit).await.unwrap_err().contains("paused"));
    fs::write(
        &state,
        br#"{"ticket":"a different Blender scene","objects":[]}"#,
    )
    .unwrap();
    assert!(agent("two", json!({"op":"status"})).await.is_err());
    assert!(!linked("two"));
    let next = agent("one", json!({"op":"status"})).await.unwrap();
    assert_eq!(next["collab"]["live"], true);
    assert_ne!(next["collab"]["epoch"], shared["collab"]["epoch"]);
    assert_eq!(
        next["collab"]["epoch"],
        fs::read_to_string(link.path("grant")).unwrap()
    );
    assert_eq!(
        read_json(&link.path("members.json")).unwrap(),
        json!({"ticket":next["ticket"],"members":["one"]})
    );
    assert!(next["collab"]["presence"].as_array().unwrap().is_empty());
    let mut stale = json!({"op":"frame","frame":10,"ticket":next["ticket"],
        "epoch":shared["collab"]["epoch"]});
    assert!(link.authorize("one", &mut stale).is_err());
    assert!(preview("two", &link.id, "2").await.is_err());
    assert!(preview("one", &link.id, "1").await.is_err());
    call("one", json!({"op":"disconnect","session":link.id}))
        .await
        .unwrap();
    assert!(!active());
}

#[tokio::test]
#[ignore = "requires Blender; never opens a window"]
async fn roundtrip() {
    let _guard = SERIAL.lock().await;
    let owner = "studio-smoke";
    let vault = tempfile::tempdir().unwrap();
    *checkpoints::TEST_ROOT.lock().unwrap() = Some(vault.path().to_owned());
    call(owner, json!({"op":"background"})).await.unwrap();
    let start = Instant::now();
    let s = loop {
        let state = call(owner, json!({"op":"status"})).await.unwrap();
        if state["phase"] == "online" {
            break state;
        }
        assert!(
            state["phase"] == "starting" && start.elapsed() < Duration::from_secs(40),
            "{state}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(s["headless"], true);
    let mut payload = json!({"op":"sync","session":s["session"],"ticket":s["ticket"],"file":s["file"],"scene":s["scene"]});
    let synced = call(owner, payload.clone()).await.unwrap();
    let model = preview(
        owner,
        s["session"].as_str().unwrap(),
        synced["snapshot"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(&model[..4], b"glTF");
    assert_eq!(synced["collab"]["live"], true);
    let mut select = payload.clone();
    select["op"] = json!("select");
    select["name"] = synced["active"].clone();
    select["uid"] = synced["uid"].clone();
    let selected = agent(owner, select).await.unwrap();
    assert_eq!(selected["active"], synced["active"]);
    assert_eq!(selected["collab"]["presence"][0]["op"], "select");
    payload["op"] = json!("frame");
    payload["epoch"] = selected["collab"]["epoch"].clone();
    payload["frame"] = json!(22);
    let framed = agent(owner, payload.clone()).await.unwrap();
    assert_eq!(framed["frame"], 22);
    payload["op"] = json!("color");
    payload.as_object_mut().unwrap().remove("epoch");
    payload["color"] = json!("#2255aa");
    payload["name"] = framed["active"].clone();
    payload["uid"] = framed["uid"].clone();
    payload["material"] = framed["material"].clone();
    let material = agent(owner, payload.clone()).await.unwrap();
    assert_eq!(material["material"]["color"], "#2255aa");
    assert_eq!(material["snapshot"], framed["snapshot"]);
    assert!(agent(owner, payload).await.is_err());

    // The same object can have an agent transform and a separate human edit.
    let base =
        json!({"session":s["session"],"ticket":s["ticket"],"file":s["file"],"scene":s["scene"]});
    let mut checkpoint = base.clone();
    checkpoint["op"] = json!("checkpoint");
    checkpoint["params"] = json!({"action":"save","name":"Before move"});
    let saved = agent(owner, checkpoint).await.unwrap();
    let mut grants = base.clone();
    grants["op"] = json!("collab");
    grants["live"] = json!(true);
    grants["guests"] = json!(["modeler"]);
    grants["epoch"] = material["collab"]["epoch"].clone();
    let live = call(owner, grants).await.unwrap();
    let cube = |scene: &Value| {
        scene["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|object| object["name"] == "Cube")
            .unwrap()
            .clone()
    };
    let mut change = base.clone();
    change["op"] = json!("edit");
    change["uid"] = cube(&live)["uid"].clone();
    change["name"] = json!("Cube");
    change["epoch"] = live["collab"]["epoch"].clone();
    change["stamp"] = cube(&live)["stamp"].clone();
    change["edit"] = json!({"kind":"location","value":[2,1,0]});
    // A lease must protect a real object across calls, but must never
    // change the user's selection or timeline when the owner is blocked.
    let mut lease = base.clone();
    lease["op"] = json!("lock");
    lease["epoch"] = live["collab"]["epoch"].clone();
    lease["params"] = json!({"action":"acquire","names":["Cube"]});
    agent("modeler", lease.clone()).await.unwrap();
    assert!(agent(owner, change.clone())
        .await
        .unwrap_err()
        .contains("locked"));
    lease["params"]["action"] = json!("release");
    agent("modeler", lease).await.unwrap();

    let moved = agent("modeler", change.clone()).await.unwrap();
    let feedback = &moved["feedback"];
    assert!(feedback["before"].is_string() && feedback["after"].is_string());
    assert_ne!(feedback["before"], feedback["after"]);
    assert_eq!(moved["frame"], 22);
    assert_eq!(moved["selected"], live["selected"]);
    let mut watch = base.clone();
    watch["op"] = json!("canvasActivity");
    let feed = call("modeler", watch.clone()).await.unwrap();
    let event = feed["events"].as_array().unwrap().last().unwrap();
    assert_eq!(event["actor"], "modeler");
    assert_eq!(event["phase"], "applied");
    assert_eq!(event["before"][0], cube(&live)["location"]);
    assert_eq!(event["points"][0], json!([2.0, 1.0, 0.0]));
    watch["revision"] = feed["revision"].clone();
    assert!(call("modeler", watch.clone()).await.unwrap().is_null());
    watch["op"] = json!("scriptTrace");
    watch["enabled"] = json!(true);
    assert!(call("modeler", watch.clone()).await.is_err());
    call(owner, watch.clone()).await.unwrap();
    let status = json!({"op":"status"});
    let setup = agent(owner, status.clone()).await.unwrap();
    assert!(agent("modeler", status).await.unwrap()["scriptReporter"].is_null());
    let script = Path::new(setup["scriptReporter"].as_str().unwrap());
    let path = script.with_file_name("activity.json");
    // A script cannot impersonate a collaborator or report a successful Studio edit.
    let batch = json!({"ticket":s["ticket"], "events":[event]});
    fs::write(&path, batch.to_string()).unwrap();
    let mut poll = base.clone();
    poll["op"] = json!("canvasActivity");
    let report = call("modeler", poll.clone()).await.unwrap();
    assert!(report["code"].is_null());
    let last = report["events"].as_array().unwrap().last().unwrap();
    assert_eq!(last["actor"], "Script");
    assert_eq!(last["phase"], "external");
    fs::write(&path, b"{").unwrap();
    let clean = call("modeler", poll).await.unwrap();
    assert_eq!(clean["events"], feed["events"]);
    watch["enabled"] = json!(false);
    call(owner, watch).await.unwrap();
    assert!(!script.exists());
    assert!(agent("modeler", change.clone())
        .await
        .unwrap_err()
        .contains("changed"));
    let mut undo = base.clone();
    undo["op"] = json!("undoEdit");
    let movement = moved["history"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["actor"] == "modeler")
        .unwrap();
    undo["changeId"] = movement["id"].clone();
    change["stamp"] = cube(&moved)["stamp"].clone();
    change["edit"] = json!({"kind":"scale","value":[1,2,3]});
    let scaled = call(owner, change.clone()).await.unwrap();
    let restored = call(owner, undo).await.unwrap();
    assert_eq!(cube(&restored)["location"], cube(&live)["location"]);
    assert_eq!(cube(&restored)["scale"], cube(&scaled)["scale"]);

    change["stamp"] = cube(&restored)["stamp"].clone();
    change["edit"] = json!({"kind":"modifier","value":"bevel"});
    let beveled = agent("modeler", change).await.unwrap();
    assert_eq!(cube(&beveled)["modifiers"][0], "Studio Bevel");
    let mut view = base.clone();
    view["op"] = json!("view");
    assert!(agent("modeler", view).await.unwrap()["image"]
        .as_str()
        .unwrap()
        .starts_with("iVBORw0KGgo"));
    // Let the actual recovery timer publish. It can save more than once while
    // the test is running, so open the named baseline by its stable ID.
    let link = ACTIVE.lock().unwrap().clone().unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    while link.recovery_due.lock().unwrap().is_some() {
        assert!(Instant::now() < until, "No recovery copy published");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    drop(link);
    let mut open = base;
    open["op"] = json!("openVersion");
    open["version"] = saved["id"].clone();
    assert!(call("modeler", open.clone()).await.is_err());
    let next = call(owner, open).await.unwrap();
    assert_ne!(next["session"], s["session"]);
    assert!(!linked("modeler"));
    let started = Instant::now();
    let branch = loop {
        let state = call(owner, json!({"op":"status"})).await.unwrap();
        if state["phase"] == "online" {
            assert_eq!(state["parentVersion"], saved["id"]);
            assert_eq!(cube(&state)["scale"], cube(&live)["scale"]);
            assert_eq!(state["collab"]["live"], true);
            break state;
        }
        assert!(state["phase"] == "starting" && started.elapsed() < Duration::from_secs(40));
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let versions = call(owner, json!({"op":"versions"})).await.unwrap();
    let versions = versions.as_array().unwrap();
    assert!(versions.iter().any(|v| v["id"] == saved["id"]));
    assert!(versions.iter().any(|v| v["id"] == next["recovery"]));
    // Two branches change location differently. Scale changed only on the
    // saved branch. A live change while reviewing must invalidate the plan.
    let context = json!({"session":branch["session"],"ticket":branch["ticket"],
        "file":branch["file"],"scene":branch["scene"]});
    let edit = |scene: &Value, kind: &str, value: [i32; 3]| {
        let mut cmd = context.clone();
        cmd["op"] = json!("edit");
        cmd["name"] = json!("Cube");
        cmd["uid"] = cube(scene)["uid"].clone();
        cmd["stamp"] = cube(scene)["stamp"].clone();
        cmd["edit"] = json!({"kind":kind,"value":value});
        call(owner, cmd)
    };
    let a = edit(&branch, "location", [2, 0, 0]).await.unwrap();
    let a = edit(&a, "scale", [2, 2, 2]).await.unwrap();
    let mut checkpoint = context.clone();
    checkpoint["op"] = json!("checkpoint");
    checkpoint["name"] = json!("Incoming");
    let incoming = call(owner, checkpoint).await.unwrap();
    let b = edit(&a, "scale", [1, 1, 1]).await.unwrap();
    let b = edit(&b, "location", [3, 0, 0]).await.unwrap();
    let mut plan = context.clone();
    plan["op"] = json!("mergePlan");
    plan["version"] = incoming["id"].clone();
    let preview = call(owner, plan.clone()).await.unwrap();
    assert_eq!(preview["changes"][0]["conflict"], true);
    assert_eq!(preview["changes"][1]["conflict"], false);
    let mut merge = plan.clone();
    merge["op"] = json!("mergeVersion");
    merge["choices"] = json!("ci");
    merge["token"] = preview["token"].clone();
    let newer = edit(&b, "location", [4, 0, 0]).await.unwrap();
    assert!(call(owner, merge.clone())
        .await
        .unwrap_err()
        .contains("changed"));
    merge["token"] = call(owner, plan).await.unwrap()["token"].clone();
    let merged = call(owner, merge).await.unwrap();
    assert_eq!(cube(&merged)["location"], cube(&newer)["location"]);
    assert_eq!(cube(&merged)["scale"], cube(&a)["scale"]);

    // Vertex moves do not necessarily alter the transform stamp. Reusing an
    // index after a mesh edit must still fail, even with a fresh outer stamp.
    let mut sculpt = context.clone();
    sculpt["name"] = json!("Cube");
    sculpt["uid"] = cube(&merged)["uid"].clone();
    sculpt["op"] = json!("study");
    sculpt["tool"] = json!("modeling");
    sculpt["params"] = json!({"element":"vertex","index":0});
    let vertex = agent(owner, sculpt.clone()).await.unwrap();
    sculpt["op"] = json!("create");
    sculpt["stamp"] = vertex["stamp"].clone();
    sculpt["params"] = json!({"token":vertex["token"],"action":"move","element":"vertex","index":0,"delta":[0.2,0,0]});
    sculpt["epoch"] = merged["collab"]["epoch"].clone();
    let moved = agent(owner, sculpt.clone()).await.unwrap();
    // The cube keeps its existing GLB. Check the actual geometry delivered to the canvas.
    assert_eq!(moved["snapshot"], merged["snapshot"]);
    let patch = &moved["deltas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Cube")
        .unwrap()["geometry"];
    let x = |key: &str| patch[key][0][0].as_f64().unwrap();
    assert!((x("after") - x("before") - 0.2).abs() < 1e-5);
    sculpt["stamp"] = cube(&moved)["stamp"].clone();
    assert!(call(owner, sculpt).await.unwrap_err().contains("changed"));

    // Roll back the mesh as well as the visible transform. All changes on a
    // previously issued ticket must expire when the .blend is loaded.
    let mut restore = context.clone();
    restore["op"] = json!("checkpoint");
    restore["epoch"] = moved["collab"]["epoch"].clone();
    restore["params"] = json!({"action":"restore","version":incoming["id"]});
    let restored = agent(owner, restore).await.unwrap();
    assert_eq!(restored["restored"], true);
    assert!(restored["png"].as_str().unwrap().starts_with("iVBOR"));
    let latest = agent(owner, json!({"op":"status"})).await.unwrap();
    assert_ne!(latest["ticket"], context["ticket"]);
    assert_eq!(latest["collab"]["live"], true);
    assert_ne!(latest["collab"]["epoch"], moved["collab"]["epoch"]);
    assert_eq!(cube(&latest)["location"], cube(&a)["location"]);
    let restored_mesh = agent(
        owner,
        json!({"op":"study","session":latest["session"],"ticket":latest["ticket"],
        "scene":latest["scene"],"file":latest["file"],"name":"Cube","uid":cube(&latest)["uid"],
        "tool":"modeling","params":{"index":0}}),
    )
    .await
    .unwrap();
    assert_eq!(restored_mesh["center"], vertex["center"]);
    call(owner, json!({"op":"disconnect"})).await.unwrap();
    let imported = super::start(owner, "background", None, Some(model)).unwrap();
    assert_eq!(imported["phase"], "starting");
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let state = call(owner, json!({"op":"status"})).await.unwrap();
        if state["phase"] == "online" {
            assert_eq!(state["active"], "Cube");
            call(owner, json!({"op":"disconnect"})).await.unwrap();
            return;
        }
        assert_eq!(state["phase"], "starting");
    }
    panic!("Timed out importing the preview in headless Blender.");
}
