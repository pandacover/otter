//! One best-effort, in-memory prefetch for the selected writable checkout.
//! The job owns no checkout lock. Sending takes any completed batches and
//! invalidates the token, so a stale worker cannot publish into a newer job.
use super::*;

#[derive(Default)]
pub(super) struct Prefetch {
    pub(super) stamps: cache::Entries,
    pub(super) bytes: BTreeMap<String, Vec<u8>>,
}

struct Job {
    root: PathBuf,
    token: Arc<()>,
    identity: String,
    prepared: Prefetch,
}
static JOB: Mutex<Option<Job>> = Mutex::new(None);

fn reserve(root: &Path) -> Option<Arc<()>> {
    let mut slot = JOB.lock().ok()?;
    if slot.as_ref().is_some_and(|j| j.root == root) {
        return None;
    }
    let token = Arc::new(());
    *slot = Some(Job {
        root: root.into(),
        token: token.clone(),
        identity: String::new(),
        prepared: Prefetch::default(),
    });
    Some(token)
}

fn cancel(token: &Arc<()>) {
    if let Ok(mut job) = JOB.lock() {
        job.take_if(|j| Arc::ptr_eq(token, &j.token));
    }
}

pub(super) fn take(root: &Path, identity: &str) -> Option<Prefetch> {
    let job = JOB.lock().ok()?.take_if(|j| j.root == root)?;
    (job.identity == identity).then_some(job.prepared)
}

pub(super) fn schedule(dir: &Path, root: &Path) {
    let Some(token) = reserve(root) else { return };
    let root = root.to_owned();
    let path = dir.join("git.sqlite3");
    tauri::async_runtime::spawn(async move {
        // Avoid scanning while switching projects or sending immediately.
        tokio::time::sleep(Duration::from_millis(175)).await;
        let worker = token.clone();
        let prepared = tauri::async_runtime::spawn_blocking(move || -> Result<()> {
            ensure!(active(&worker) && root.join(".git").exists(), "No work");
            idle(&root)?;
            if path.exists() {
                let db =
                    Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                ensure!(!cache::has_cached(&db, &root), "Already cached");
            }
            prepare(&root, &worker)
        })
        .await;
        if matches!(prepared, Ok(Ok(()))) {
            tokio::time::sleep(Duration::from_secs(180)).await;
        }
        cancel(&token);
    });
}

fn active(token: &Arc<()>) -> bool {
    JOB.lock().is_ok_and(|slot| {
        slot.as_ref()
            .is_some_and(|job| Arc::ptr_eq(token, &job.token))
    })
}

fn prepare(root: &Path, token: &Arc<()>) -> Result<()> {
    ensure!(active(token) && canonical(root)? == root, "Project changed");
    let (identity, _, _) = checkout(root)?;
    // No status/diff, project filters or untracked files during warm-up.
    let list = |ignored: bool| {
        let mut args = vec!["-c", "core.fsmonitor=false", "ls-files", "--cached", "-z"];
        if ignored {
            args.extend(["--ignored", "--exclude-standard"]);
        }
        git(root, &args)
    };
    let tracked = list(false)?;
    ensure!(
        tracked.split_terminator('\0').count() <= 50_000,
        "Over path budget"
    );
    let ignored = list(true)?;
    let excluded: BTreeSet<_> = ignored.split_terminator('\0').collect();
    let names: Vec<_> = tracked
        .split_terminator('\0')
        .filter(|name| !excluded.contains(name) && !sensitive(name))
        .collect();
    let mut remaining = BUDGET;
    for batch in names.chunks(32) {
        if !active(token) || remaining == 0 {
            break;
        }
        idle(root)?;
        let stamps = Mutex::new(BTreeMap::new());
        let results = scan::inspect(root, batch, |name, file| {
            let stamp = cache::stamp(file)?;
            stamps.lock().unwrap().insert(name.to_owned(), stamp);
            None
        });
        let mut stamps = stamps.into_inner().unwrap();
        let mut slot = JOB.lock().map_err(|_| anyhow!("Prefetch unavailable"))?;
        let Some(job) = slot.as_mut().filter(|j| Arc::ptr_eq(token, &j.token)) else {
            break;
        };
        job.identity.clone_from(&identity);
        for (&name, result) in batch.iter().zip(results) {
            let scan::Inspection::Data(key, data) = result else {
                continue;
            };
            let Some(stamp) = stamps.remove(name) else {
                continue;
            };
            if data.len() != stamp.len || data.len() > remaining {
                continue;
            }
            remaining -= data.len();
            job.prepared.stamps.insert(name.to_owned(), (stamp, key));
            job.prepared.bytes.insert(name.to_owned(), data);
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn prefetch_revalidates_content_and_never_persists_until_capture() -> Result<()> {
    let (_tmp, root) = super::tests::fixture()?;
    let data = tempfile::tempdir()?;
    let mut db = database(data.path())?;
    git(&root, &["update-index", "--assume-unchanged", "settings"])?;
    fs::write(root.join("filtered"), "ignored")?;
    fs::write(root.join(".env"), "private")?;
    fs::write(root.join("credential-test"), "token=not-for-storage")?;
    fs::write(root.join("accepted"), "stable")?;
    git(
        &root,
        &["add", "filtered", ".env", "credential-test", "accepted"],
    )?;
    super::tests::commit_fixture(&root)?;
    let token = reserve(&root).unwrap();
    assert!(reserve(&root).is_none());
    prepare(&root, &token)?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM blobs", [], |r| r.get::<_, i64>(0))?,
        0
    );
    let path = root.join("settings");
    let old = path.metadata()?.modified()?;
    std::thread::sleep(Duration::from_millis(32));
    fs::write(&path, "timeout=45")?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(old)?;
    fs::write(root.join(".gitignore"), "filtered\n")?;
    let mut p = json!({"threadId":"task","runId":"one"});
    let capture_info = capture(&mut db, &root, "before", &p)?;
    p["id"] = capture_info["id"].clone();
    assert_eq!(capture_info["warmed"], 2);
    assert!(!active(&token));
    let (snap, _) = load(&db, &root, &p)?;
    assert_eq!(bytes(&db, &snap, "settings")?, b"timeout=45");
    assert_eq!(bytes(&db, &snap, "accepted")?, b"stable");
    for name in [".env", "filtered", "credential-test"] {
        assert!(!snap.files.contains_key(name));
    }
    capture(&mut db, &root, "after", &p)?;
    Ok(())
}
