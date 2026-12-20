use super::*;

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

fn snapshot(root: &Path) -> Result<(Snapshot, BTreeMap<String, Vec<u8>>)> {
    let initial = state(root)?;
    let mut blobs = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut gaps = BTreeMap::new();
    let mut budget = BUDGET;
    let list = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    // Dirty paths first, so a large clean tree cannot crowd out existing edits.
    let mut pending: Paths = list.split_terminator('\0').map(str::to_owned).collect();
    let ignored = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--ignored",
            "--exclude-standard",
        ],
    )?;
    for name in ignored.split_terminator('\0') {
        pending.remove(name);
    }
    ensure!(
        pending.len() <= 50_000,
        "Over 50,000 paths. Checkpoint unavailable."
    );
    let mut order = vec![];
    for row in &initial.changes {
        if row.unstaged == "D" && !root.join(&row.path).try_exists()? {
            pending.remove(&row.path);
            continue;
        }
        if pending.remove(&row.path) {
            order.push(row.path.clone());
        }
    }
    order.extend(pending);
    let secret = regex::bytes::Regex::new(
        r"(?i)-----BEGIN [A-Z ]*PRIVATE KEY-----|(?:gh[pousr]_|sk-)[a-z0-9_-]{20,}|AKIA[A-Z0-9]{16}|(?:password|api[_-]?key|secret|token)\s*[:=]\s*\S{8,}",
    )?;
    for name in order {
        let skip = if sensitive(&name) {
            Some("Sensitive path")
        } else if budget == 0 {
            Some("Checkpoint limit")
        } else {
            match files::read_path(root, &name) {
                Ok(data) if secret.is_match(&data) => Some("Potential credential"),
                Ok(data) if files::binary(&data) => Some("Binary"),
                Ok(data) if data.len() > budget => Some("Checkpoint limit"),
                Ok(data) => {
                    let key = hash(&data);
                    files.insert(name.clone(), key.clone());
                    blobs.entry(key).or_insert_with(|| {
                        budget -= data.len();
                        data
                    });
                    None
                }
                Err(_) => Some("Missing, linked, oversized or unreadable"),
            }
        };
        if let Some(reason) = skip {
            gaps.insert(name, reason.into());
        }
    }
    let unstable = initial != state(root)?;
    Ok((
        Snapshot {
            state: initial,
            files,
            gaps,
            unstable,
        },
        blobs,
    ))
}

pub(super) fn capture(db: &mut Connection, root: &Path, action: &str, p: &Value) -> Result<Value> {
    let thread = field(p, "threadId")?;
    let run = field(p, "runId")?;
    let key = json!([thread, run]).to_string();
    let start = action == "before";
    {
        let mut live = ACTIVE
            .lock()
            .map_err(|_| anyhow!("Turn state unavailable"))?;
        if start {
            ensure!(
                !live.contains_key(root),
                "Another turn is still running in this checkout."
            );
            live.insert(root.into(), key);
        } else {
            ensure!(
                live.get(root) == Some(&key),
                "No matching active checkpoint. Restore unavailable."
            );
            live.remove(root);
        }
    }
    let mut warnings=vec!["Ignored files and detected secrets are excluded. Changes are observations and may include other writers.".to_owned()];
    let (snap, blobs) = match snapshot(root) {
        Ok(s) => s,
        Err(e) => {
            warnings.push(format!("No checkpoint. {e:#}"));
            return Ok(json!({"available":false,"warnings":warnings}));
        }
    };
    if !snap.gaps.is_empty() {
        warnings.push(format!("{} paths could not be captured.", snap.gaps.len()));
    }
    if snap.unstable {
        warnings.push("Checkout changed during capture. Restoration disabled.".into());
    }
    let tx = db.transaction()?;
    let encoded = serde_json::to_string(&snap)?;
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
                "SELECT id FROM turns WHERE root=? AND thread=? AND run=? AND after IS NULL",
                params![path, thread, run],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            warnings.push("Baseline unavailable. No restoration possible.".into());
            return Ok(json!({"available":false,"warnings":warnings}));
        };
        tx.execute("UPDATE turns SET after=? WHERE id=?", params![encoded, id])?;
        id
    };
    {
        let mut add = tx.prepare("INSERT OR IGNORE INTO blobs VALUES(?,?)")?;
        let mut link = tx.prepare("INSERT OR IGNORE INTO images VALUES(?,?)")?;
        for (key, data) in blobs {
            add.execute(params![key, data])?;
            link.execute(params![id, key])?;
        }
    }
    tx.execute("DELETE FROM turns WHERE root=? AND thread=? AND id NOT IN (SELECT id FROM turns WHERE root=? AND thread=? ORDER BY id DESC LIMIT 8)",params![path,thread,path,thread])?;
    tx.execute(
        "DELETE FROM blobs WHERE NOT EXISTS (SELECT 1 FROM images WHERE images.hash=blobs.hash)",
        [],
    )?;
    tx.commit()?;
    Ok(
        json!({"available":true,"id":id,"warnings":warnings,"captured":snap.files.len(),"excluded":snap.gaps.len()}),
    )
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
    if action == "history" {
        let mut q=db.prepare("SELECT id,run,started,after IS NOT NULL FROM turns WHERE root=? AND thread=? ORDER BY id DESC LIMIT 8")?;
        let rows=q.query_map(params![root.to_string_lossy(),field(p,"threadId")?],|r|
            Ok(json!({"id":r.get::<_,i64>(0)?,"runId":r.get::<_,String>(1)?,"started":r.get::<_,String>(2)?,"complete":r.get::<_,bool>(3)?})))?;
        return Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?));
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
    if let Some(after) = &after {
        gaps.extend(after.gaps.clone());
        let paths: BTreeSet<_> = before.files.keys().chain(after.files.keys()).collect();
        for name in paths {
            let old = before.files.get(name);
            let new = after.files.get(name);
            if old == new || gaps.contains_key(name) {
                continue;
            }
            let reason = safe(&before, after, &current, name)
                .err()
                .map(|e| e.to_string());
            rows.push(json!({"path":name,"reason":reason,"kind":if old.is_none(){"A"}else if new.is_none(){"D"}else{"M"}}));
        }
    }
    Ok(
        json!({"initial":before.state.changes,"head":before.state.head,"rows":rows,"excluded":gaps.len(),
        "gaps":gaps.into_iter().take(40).collect::<BTreeMap<_,_>>(),"complete":after.is_some()}),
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
