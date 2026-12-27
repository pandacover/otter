use super::*;
mod cache;
#[cfg(windows)]
mod cold;
mod persistence;
mod rewind;
pub(super) use rewind::rewind;
mod scan;
#[cfg(test)]
mod tests;
mod warm;
mod watch;

pub(super) fn schedule_warm(dir: &Path, root: &Path) {
    warm::schedule(dir, root);
}

const BUDGET: usize = 32 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    state: State,
    files: BTreeMap<String, String>,
    gaps: BTreeMap<String, String>,
    unstable: bool,
}

fn sensitive(path: &str) -> bool {
    path.to_ascii_lowercase().split('/').any(|s| {
        s.starts_with(".env")
            || s.starts_with("id_rsa")
            || s.starts_with("id_ed25519")
            || matches!(
                s,
                ".ssh"
                    | ".aws"
                    | ".npmrc"
                    | ".netrc"
                    | ".pypirc"
                    | ".git-credentials"
                    | "auth.json"
            )
            || [
                "secret",
                "credentials",
                "password",
                ".pem",
                ".key",
                ".p12",
                ".pfx",
                ".kdbx",
            ]
            .iter()
            .any(|k| s.contains(k))
    })
}

struct Capture {
    snap: Snapshot,
    // Reused hashes still need a link to the new turn but no second blob write.
    blobs: BTreeMap<String, Option<Vec<u8>>>,
    stamps: cache::Entries,
    reused: usize,
    warmed: usize,
    git_blobs: usize,
    avoided_opens: usize,
    inspection_ms: u64,
}

fn snapshot(root: &Path, prior: Option<&cache::Entries>) -> Result<Capture> {
    inspect_snapshot(root, prior, checkpoint_state(root)?)
}

fn inspect_snapshot(
    root: &Path,
    prior: Option<&cache::Entries>,
    (initial, mut pending): (State, Paths),
) -> Result<Capture> {
    use scan::Inspection;
    let started = Instant::now();
    // Live review/restore passes None and must always inspect fresh bytes.
    // A foreground snapshot never waits for an in-progress prefetch.
    let mut prefetch = prior
        .and_then(|_| warm::take(root, &initial.identity))
        .unwrap_or_default();
    ensure!(
        pending.len() <= 50_000,
        "Over 50,000 paths. Checkpoint unavailable."
    );
    let mut blobs = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut gaps = BTreeMap::new();
    let mut budget = BUDGET;
    let mut stamps = cache::Entries::new();
    let mut reused = 0;
    let mut warmed = 0;
    let mut avoided_opens = 0;

    // Preserve deterministic dirty-first priority. Always read dirty,
    // untracked and renamed files, even on a matching timestamp.
    let mut dirty = vec![];
    for row in &initial.changes {
        if row.unstaged == "D" && !root.join(&row.path).try_exists()? {
            pending.remove(&row.path);
            continue;
        }
        if pending.remove(&row.path) {
            dirty.push(row.path.clone());
        }
        if let Some(from) = &row.from {
            if pending.remove(from) {
                dirty.push(from.clone());
            }
        }
    }
    let clean = pending.into_iter().collect::<Vec<_>>();
    #[cfg(windows)]
    let from_git = if prior.is_some_and(|e| e.is_empty()) && prefetch.stamps.is_empty() {
        if let Some(prepared) = cold::prepare(root, &initial, &clean) {
            prefetch = prepared;
            true
        } else {
            false
        }
    } else {
        false
    };
    #[cfg(not(windows))]
    let from_git = false;
    let mut git_blobs = 0;
    let prior = match prior {
        Some(entries) if !entries.is_empty() && entries.matches(&initial.identity) => {
            prefetch = warm::Prefetch::default();
            Some(entries)
        }
        Some(_) => Some(&prefetch.stamps),
        None => None,
    };
    // Query identities and timestamps without opening file contents where
    // supported. Only the current Git state determines which paths qualify,
    // so ignore rules, dirty paths and the capture budget still apply.
    let unchanged = prior
        .filter(|entries| !entries.is_empty())
        .map(|entries| watch::unchanged(root, entries))
        .unwrap_or_default();
    for (group, caching) in [(&dirty, None), (&clean, prior)] {
        // Bound transient file bytes independently of the unique-blob budget.
        for batch in group.chunks(32) {
            if budget == 0 {
                for name in batch {
                    gaps.insert(name.clone(), "Checkpoint limit".into());
                }
                continue;
            }
            // Only dispatch uncertain paths to the file readers. Merge in
            // original order so a hit cannot displace a higher-priority miss.
            let mut names = Vec::with_capacity(batch.len());
            let mut hits = Vec::with_capacity(batch.len());
            for name in batch {
                let hit = caching
                    .filter(|_| unchanged.contains(name))
                    .and_then(|entries| entries.get(name));
                if hit.is_none() {
                    names.push(name.as_str());
                }
                hits.push(hit);
            }
            let observed = Mutex::new(BTreeMap::new());
            let output = scan::inspect(root, &names, |name, file| {
                let previous = caching?;
                let stamp = cache::stamp(file)?;
                let hit = previous.get(name).and_then(|(old, key)| {
                    (old == &stamp).then(|| Inspection::Reuse(key.clone(), stamp.len))
                });
                observed.lock().unwrap().insert(name.to_owned(), stamp);
                hit
            });
            let mut observed = observed.into_inner().unwrap();
            let mut inspected = output.into_iter();
            for (name, hit) in batch.iter().zip(hits) {
                let result = if let Some((stamp, key)) = hit {
                    Inspection::Reuse(key.clone(), stamp.len)
                } else {
                    inspected.next().context("Missing file inspection")?
                };
                let (key, len, mut data) = match result {
                    Inspection::Skip(reason) => {
                        gaps.insert(name.clone(), reason.into());
                        continue;
                    }
                    Inspection::Data(key, data) => (key, data.len(), Some(data)),
                    Inspection::Reuse(key, len) => (key, len, None),
                };
                if !blobs.contains_key(&key) && len > budget {
                    gaps.insert(name.clone(), "Checkpoint limit".into());
                    continue;
                }
                if data.is_none() {
                    // Prefetched bytes have no backing SQLite blob yet.
                    if let Some(bytes) = prefetch.bytes.remove(name) {
                        if from_git {
                            git_blobs += 1
                        } else {
                            warmed += 1
                        }
                        data = Some(bytes);
                    } else {
                        reused += 1;
                    }
                }
                if let Some((stamp, _)) = hit {
                    avoided_opens += usize::from(data.is_none());
                    stamps.insert(name.clone(), (stamp.clone(), key.clone()));
                } else if let Some(stamp) = observed.remove(name).filter(|s| s.len == len) {
                    stamps.insert(name.clone(), (stamp, key.clone()));
                }
                files.insert(name.clone(), key.clone());
                blobs.entry(key).or_insert_with(|| {
                    budget -= len;
                    data
                });
            }
        }
    }
    let inspection_ms = started.elapsed().as_millis() as u64;
    let unstable = initial != state(root)?;
    Ok(Capture {
        snap: Snapshot {
            state: initial,
            files,
            gaps,
            unstable,
        },
        blobs,
        stamps,
        reused,
        warmed,
        git_blobs,
        avoided_opens,
        inspection_ms,
    })
}

pub(super) fn capture(db: &mut Connection, root: &Path, action: &str, p: &Value) -> Result<Value> {
    let thread = field(p, "threadId")?;
    let run = field(p, "runId")?;
    let key = json!([thread, run]).to_string();
    let start = action == "before";
    let shared = {
        let mut live = ACTIVE
            .lock()
            .map_err(|_| anyhow!("Turn state unavailable"))?;
        if start {
            let runs = live.entry(root.into()).or_default();
            ensure!(!runs.contains_key(&key), "Duplicate active checkpoint.");
            let overlap = !runs.is_empty();
            for peer in runs.values_mut() {
                *peer = true;
            }
            runs.insert(key.clone(), overlap);
            overlap
        } else {
            *live
                .get(root)
                .and_then(|runs| runs.get(&key))
                .context("No matching active checkpoint. Restore unavailable.")?
                || p["shared"] == true
        }
    };
    let edits = (!start && shared).then_some(&p["edits"]);
    let saved = persist(db, root, thread, run, start, edits);
    if !start || saved.is_err() {
        let mut live = ACTIVE
            .lock()
            .map_err(|_| anyhow!("Turn state unavailable"))?;
        if let Some(runs) = live.get_mut(root) {
            runs.remove(&key);
            if runs.is_empty() {
                live.remove(root);
            }
        }
    }
    saved
}

/// Revalidate an end snapshot after checking the latest Git eligibility.
/// Stamps only cover clean files. Re-read every remaining eligible path
/// (including dirty and untracked files) and require exact matches.
fn previous_end(
    db: &Connection,
    root: &Path,
    thread: &str,
    prior: &cache::Entries,
    (current, paths): &(State, Paths),
) -> Option<(Snapshot, String, u64)> {
    if !cfg!(windows) || prior.is_empty() || !prior.matches(&current.identity) {
        return None;
    }
    let started = Instant::now();
    let encoded: String = db
        .query_row(
            "SELECT after FROM turns WHERE id=? AND root=? AND thread=?
         AND length(CAST(after AS BLOB))<=?",
            params![
                prior.source_turn()?,
                root.to_string_lossy(),
                thread,
                (MAX_OUTPUT * 2) as i64
            ],
            |row| row.get(0),
        )
        .ok()?;
    let snap: Snapshot = serde_json::from_str(&encoded).ok()?;
    if snap.unstable
        || !snap.gaps.is_empty()
        || snap.state != *current
        || !paths.iter().eq(snap.files.keys())
        || snap.files.len() > 50_000
        || snap.files.len().saturating_sub(prior.len()) > 32
    {
        return None;
    }
    let mut read = vec![];
    for (name, key) in &snap.files {
        match prior.get(name) {
            Some((_, old)) if key == old => (),
            Some(_) => return None,
            None => read.push(name.as_str()),
        }
    }
    if read.len() + prior.len() != snap.files.len() {
        return None;
    }
    for (name, observed) in read.iter().zip(scan::inspect(root, &read, |_, _| None)) {
        if !matches!(observed,scan::Inspection::Data(key,_) if key==snap.files[*name]) {
            return None;
        }
    }
    if watch::unchanged(root, prior).len() != prior.len() {
        return None;
    }
    Some((snap, encoded, started.elapsed().as_millis() as u64))
}

fn persist(
    db: &mut Connection,
    root: &Path,
    thread: &str,
    run: &str,
    start: bool,
    shared_edits: Option<&Value>,
) -> Result<Value> {
    let mut warnings=vec!["Ignored files and detected secrets are excluded. Changes are observations and may include other writers.".to_owned()];
    // An unavailable baseline still reserves the checkout until the turn ends.
    // Release it without paying for another scan when no comparison is possible.
    if !start && !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE root=? AND thread=? AND run=? AND after IS NULL)",
        params![root.to_string_lossy(), thread, run],
        |row| row.get::<_, bool>(0),
    )? {
        warnings.push("Baseline unavailable. No restoration possible.".into());
        return Ok(json!({"available":false,"warnings":warnings}));
    }
    // Fetch restart metadata while Git is inspecting this verified checkout.
    // Keep SQLite on its owner thread and join before using either result.
    let (prior, state) = std::thread::scope(|scope| {
        let read = scope.spawn(|| checkpoint_state(root));
        let prior = cache::take(db, root);
        (
            prior,
            read.join()
                .unwrap_or_else(|_| Err(anyhow!("Git inspection failed"))),
        )
    });
    let prior = prior?;
    // Reuse only the exact eligible path set. Ignore rules can change
    // without moving HEAD or the index. Each new turn owns its links,
    // so expiry or deletion of the source cannot break the new baseline.
    let previous = state
        .as_ref()
        .ok()
        .filter(|_| start)
        .and_then(|current| previous_end(db, root, thread, &prior, current));
    if let Some((snap, encoded, inspection_ms)) = previous {
        let saving = Instant::now();
        let path = root.to_string_lossy();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO turns(root,thread,run,started,before) VALUES(?,?,?,?,?)",
            params![path, thread, run, chrono::Utc::now().to_rfc3339(), encoded],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT OR IGNORE INTO images(turn,hash) SELECT ?,value FROM json_each(?, '$.files')",
            params![id, encoded],
        )?;
        persistence::retain_latest(&tx, &path, thread)?;
        tx.commit()?;
        let hits = prior.len();
        cache::store(root, id, run, &snap.state.identity, prior);
        return Ok(json!({"available":true,"id":id,"warnings":warnings,
                "captured":snap.files.len(),"excluded":0,"reused":snap.files.len(),
                "avoidedOpens":hits,"warmed":0,"gitBlobs":0,"directReuse":true,
                "inspectionMs":inspection_ms,"persistenceMs":saving.elapsed().as_millis()}));
    }
    let Capture {
        mut snap,
        blobs,
        stamps,
        reused,
        avoided_opens,
        warmed,
        git_blobs,
        inspection_ms,
    } = match state.and_then(|state| inspect_snapshot(root, Some(&prior), state)) {
        Ok(s) => s,
        Err(e) => {
            warnings.push(format!("No checkpoint. {e:#}"));
            return Ok(json!({"available":false,"warnings":warnings}));
        }
    };
    if let Some(edits) = shared_edits {
        let encoded: String = db.query_row(
            "SELECT before FROM turns WHERE root=? AND thread=? AND run=?",
            params![root.to_string_lossy(), thread, run],
            |row| row.get(0),
        )?;
        rewind::filter_shared(&serde_json::from_str(&encoded)?, &mut snap, edits);
        warnings.push("Shared checkout. Only verified native edits by this task are eligible for restoration.".into());
    }
    if !snap.gaps.is_empty() {
        warnings.push(format!("{} paths could not be captured.", snap.gaps.len()));
    }
    if snap.unstable {
        warnings.push("Checkout changed during capture. Restoration disabled.".into());
    }
    let saving = Instant::now();
    let encoded = serde_json::to_string(&snap)?;
    let tx = db.transaction()?;
    let path = root.to_string_lossy();
    let id = if start {
        tx.execute(
            "INSERT INTO turns(root,thread,run,started,before) VALUES(?,?,?,?,?)",
            params![path, thread, run, chrono::Utc::now().to_rfc3339(), encoded],
        )?;
        tx.last_insert_rowid()
    } else {
        let id: Option<i64> = tx
            .query_row(
                "UPDATE turns SET after=? WHERE root=? AND thread=? AND run=? AND after IS NULL
                 RETURNING id",
                params![encoded, path, thread, run],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            warnings.push("Baseline unavailable. No restoration possible.".into());
            return Ok(json!({"available":false,"warnings":warnings}));
        };
        id
    };
    let same_turn = !start && prior.source_turn() == Some(id);
    persistence::attach(&tx, id, blobs, same_turn)?;
    if start {
        // Link the new turn before pruning its potential source of reused bytes.
        persistence::retain_latest(&tx, &path, thread)?;
    } else if !snap.unstable {
        cache::save(&tx, id, &snap, &encoded, &stamps);
    }
    tx.commit()?;
    let persistence_ms = saving.elapsed().as_millis() as u64;
    if !snap.unstable {
        cache::store(root, id, run, &snap.state.identity, stamps);
    }
    Ok(
        json!({"available":true,"id":id,"warnings":warnings,"captured":snap.files.len(),
               "excluded":snap.gaps.len(),"reused":reused,"avoidedOpens":avoided_opens,
               "warmed":warmed,"gitBlobs":git_blobs,"directReuse":false,"inspectionMs":inspection_ms,"persistenceMs":persistence_ms}),
    )
}

// Only delete checkpoint records that no longer have a local thread. Check
// against the actual session database, never a caller-provided list of IDs.
pub(super) fn storage(dir: &Path, action: &str, p: &Value) -> Result<Value> {
    let mut db = database(dir)?;
    let sessions = dir.join(
        if matches!(std::env::var("ZERO_BENCH").as_deref(), Ok("C" | "D")) {
            "bench-session.sqlite"
        } else {
            "session.sqlite"
        },
    );
    ensure!(sessions.is_file(), "Session database unavailable.");
    let url = tauri::Url::from_file_path(sessions).map_err(|_| anyhow!("Invalid session path"))?;
    db.execute("ATTACH DATABASE ? AS sessions", [format!("{url}?mode=ro")])?;
    let tx = db.transaction()?;
    if action == "purgeDeleted" {
        ensure!(p["confirmed"] == true, "Confirm checkpoint cleanup.");
        let target = p["threadId"].as_str();
        let deleted = tx.execute(
            "DELETE FROM turns WHERE (?1 IS NULL OR thread=?1) AND NOT EXISTS
            (SELECT 1 FROM sessions.threads WHERE id=turns.thread)",
            [target],
        )?;
        tx.execute(
            "DELETE FROM expired WHERE (?1 IS NULL OR thread=?1) AND NOT EXISTS
            (SELECT 1 FROM sessions.threads WHERE id=expired.thread)",
            [target],
        )?;
        // Only explicit cleanup sweeps for legacy orphans. Normal retention
        // reclaims the affected hashes via the prune_unused_blob trigger.
        tx.execute("DELETE FROM blobs WHERE NOT EXISTS (SELECT 1 FROM images WHERE images.hash=blobs.hash)", [])?;
        tx.commit()?;
        return Ok(json!({"deleted":deleted}));
    }
    let (count, bytes, orphaned):(i64,i64,i64)=tx.query_row(
        "SELECT count(*), (SELECT coalesce(sum(length(data)),0) FROM blobs),
        coalesce(sum(NOT EXISTS (SELECT 1 FROM sessions.threads WHERE id=t.thread)),0) FROM turns t", [],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    Ok(json!({"count":count,"bytes":bytes,"orphaned":orphaned}))
}

fn load(db: &Connection, root: &Path, p: &Value) -> Result<(Snapshot, Option<Snapshot>)> {
    let (before, after): (String, Option<String>) = db
        .query_row(
            "SELECT before,after FROM turns WHERE id=? AND root=? AND thread=?",
            params![
                p["id"].as_i64().context("Choose a turn")?,
                root.to_string_lossy(),
                field(p, "threadId")?
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("Checkpoint unavailable. Refresh turn history.")?;
    Ok((
        serde_json::from_str(&before)?,
        after.map(|s| serde_json::from_str(&s)).transpose()?,
    ))
}

fn bytes(db: &Connection, snap: &Snapshot, name: &str) -> Result<Vec<u8>> {
    ensure!(
        !snap.gaps.contains_key(name),
        "Path outside checkpoint coverage."
    );
    if let Some(key) = snap.files.get(name) {
        let data: Vec<u8> =
            db.query_row("SELECT data FROM blobs WHERE hash=?", [key], |r| r.get(0))?;
        ensure!(hash(&data) == *key, "Checkpoint bytes failed verification.");
        return Ok(data);
    }
    Ok(vec![])
}

pub(super) fn diff(db: &Connection, root: &Path, p: &Value) -> Result<String> {
    let name = field(p, "path")?;
    let (before, after) = load(db, root, p)?;
    if after.is_none() && p["mode"] == "live" {
        // Never write a delayed snapshot into history as the end of the turn.
        let Capture {
            snap: live, blobs, ..
        } = snapshot(root, None)?;
        ensure!(
            before.state.identity == live.state.identity,
            "Repository changed."
        );
        ensure!(
            !live.gaps.contains_key(name),
            "Path outside current coverage."
        );
        let current = live.files.get(name);
        ensure!(
            current == p["liveHash"].as_str().map(str::to_owned).as_ref(),
            "{GAP}"
        );
        let data = current
            .and_then(|k| blobs.get(k))
            .and_then(Option::as_deref)
            .unwrap_or_default();
        return files::compare(&bytes(db, &before, name)?, data);
    }
    let after = after.context("Missing end checkpoint")?;
    files::compare(&bytes(db, &before, name)?, &bytes(db, &after, name)?)
}

fn safe(before: &Snapshot, after: &Snapshot, current: &State, path: &str) -> Result<()> {
    let initial = &before.state;
    ensure!(
        !before.unstable && !after.unstable,
        "Concurrent changes during capture"
    );
    for s in [initial, &after.state] {
        ensure!(
            s.identity == current.identity
                && s.head == current.head
                && s.index == current.index
                && s.branch == current.branch,
            "Repository, branch, HEAD or index changed"
        );
    }
    for s in [initial, &after.state, current] {
        ensure!(
            !s.changes
                .iter()
                .any(|c| (c.path == path || c.from.as_deref() == Some(path))
                    && (c.from.is_some()
                        || c.staged == "U"
                        || c.unstaged == "U"
                        || c.staged == "T"
                        || c.unstaged == "T"
                        || c.staged == c.unstaged && matches!(c.staged.as_str(), "A" | "D"))),
            "Rename, conflict or type change"
        );
    }
    let pre = before.files.get(path).context("No verified preimage")?;
    let post = after.files.get(path).context("No verified postimage")?;
    ensure!(post != pre, "No observed file change");
    ensure!(
        hash(files::read_path(&current.root, path)?) == *post,
        "Changed after turn"
    );
    Ok(())
}

pub(super) fn review(db: &Connection, root: &Path, action: &str, p: &Value) -> Result<Value> {
    if matches!(action, "history" | "summaries") {
        let mut q=db.prepare("SELECT id,run,started,after IS NOT NULL FROM turns WHERE root=? AND thread=? ORDER BY id DESC LIMIT 8")?;
        let rows=q.query_map(params![root.to_string_lossy(),field(p,"threadId")?],|r|
            Ok(json!({"id":r.get::<_,i64>(0)?,"runId":r.get::<_,String>(1)?,"started":r.get::<_,String>(2)?,"complete":r.get::<_,bool>(3)?})))?;
        let mut entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        if action == "summaries" {
            for item in &mut entries {
                let (before, after) =
                    load(db, root, &json!({"id":item["id"],"threadId":p["threadId"]}))?;
                if let Some(after) = after {
                    let paths: BTreeSet<_> =
                        before.files.keys().chain(after.files.keys()).collect();
                    item["count"] = json!(paths
                        .into_iter()
                        .filter(|&path| {
                            !before.gaps.contains_key(path)
                                && !after.gaps.contains_key(path)
                                && before.files.get(path) != after.files.get(path)
                        })
                        .count());
                    item["limited"] = json!(
                        !before.gaps.is_empty()
                            || !after.gaps.is_empty()
                            || before.unstable
                            || after.unstable
                    );
                }
            }
        }
        if action == "summaries" {
            let mut expired = db.prepare("SELECT run FROM expired WHERE root=? AND thread=?")?;
            let runs = expired.query_map(
                params![root.to_string_lossy(), field(p, "threadId")?],
                |r| r.get::<_, String>(0),
            )?;
            for run in runs {
                entries.push(json!({"runId":run?, "expired":true}))
            }
        }
        return Ok(Value::Array(entries));
    }
    let (before, after) = load(db, root, p)?;
    let current = state(root)?;
    if action == "restorePreview" {
        idle(root)?;
        let path = field(p, "path")?;
        let after = after.context("No end checkpoint")?;
        safe(&before, &after, &current, path)?;
        let old = bytes(db, &before, path)?;
        let new = bytes(db, &after, path)?;
        let token = hash(serde_json::to_vec(&(
            p["id"].clone(),
            path,
            &current,
            &before.files[path],
            &after.files[path],
        ))?);
        return Ok(
            json!({"token":token,"path":path,"diff":files::compare(&new,&old)?,"branch":current.branch}),
        );
    }
    let mut rows = vec![];
    let mut gaps = before.gaps.clone();
    let live = if after.is_none() {
        Some(snapshot(root, None)?.snap)
    } else {
        None
    };
    if let Some(after) = after.as_ref().or(live.as_ref()) {
        if live.is_some() {
            ensure!(
                after.state.identity == before.state.identity,
                "Repository changed."
            )
        }
        gaps.extend(after.gaps.clone());
        let paths: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
        for name in paths {
            let old = before.files.get(name);
            let new = after.files.get(name);
            if old == new || gaps.contains_key(name) {
                continue;
            }
            let reason = if live.is_some() {
                None
            } else {
                safe(&before, after, &current, name)
                    .err()
                    .map(|e| e.to_string())
            };
            rows.push(json!({"path":name,"liveHash":new,"reason":reason,"kind":if old.is_none(){"A"}else if new.is_none(){"D"}else{"M"}}));
        }
    }
    Ok(
        json!({"initial":before.state.changes,"head":before.state.head,"rows":rows,"excluded":gaps.len(),
        "gaps":gaps.into_iter().take(40).collect::<BTreeMap<_,_>>(),"complete":after.is_some(),"unstable":before.unstable || live.as_ref().is_some_and(|s|s.unstable)}),
    )
}

pub(super) fn restore(dir: &Path, db: &Connection, root: &Path, p: &Value) -> Result<Value> {
    let preview = review(db, root, "restorePreview", p)?;
    ensure!(field(p, "token")? == preview["token"], "{GAP}");
    let (before, after) = load(db, root, p)?;
    let after = after.context("Missing end checkpoint")?;
    let name = field(p, "path")?;
    let dest = files::resolve(root, name)?;
    let folder = dest.parent().context("Missing parent directory")?;
    let backup = dir.join("recovery");
    fs::create_dir_all(&backup)?;
    let recovery = backup.join(format!("{}.bak", uuid::Uuid::new_v4()));
    let mut f = fs::File::create_new(&recovery)?;
    f.write_all(&bytes(db, &after, name)?)?;
    f.sync_all()?;
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    temp.write_all(&bytes(db, &before, name)?)?;
    temp.as_file().sync_all()?;
    safe(&before, &after, &state(root)?, name)?;
    // Move the exact live object aside. Never overwrite a new edit appearing in its place.
    let aside = folder.join(format!(".zero-{}.bak", uuid::Uuid::new_v4()));
    fs::rename(&dest, &aside)?;
    let result = (|| -> Result<()> {
        ensure!(hash(fs::read(&aside)?) == after.files[name], "{GAP}");
        temp.persist_noclobber(&dest)?;
        Ok(())
    })();
    if let Err(error) = result {
        // Hard linking fails if another process recreated the path in the meantime.
        if fs::hard_link(&aside, &dest).is_ok() {
            fs::remove_file(&aside)?;
            return Err(error);
        }
        bail!(
            "Restore stopped. Inspect {} and {}. {error}",
            dest.display(),
            aside.display()
        );
    }
    fs::remove_file(&aside)
        .with_context(|| format!("Restored. Extra copy remains at {}", aside.display()))?;
    Ok(json!({"recovery":recovery}))
}
