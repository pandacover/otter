//! Restore only the paths changed by the supplied runs. A checkout-wide
//! reset would also roll back edits between turns and edits by other tasks.
use super::*;

fn path_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

/// A shared checkout's diff is not evidence of authorship. Only attribute a
/// complete chain of successful native edits, matching both captured endpoints.
/// Persist gaps so the single-file review and restore paths enforce this too.
pub(super) fn filter_shared(before: &Snapshot, after: &mut Snapshot, edits: &Value) {
    let mut verified = BTreeMap::new();
    for edit in edits.as_array().into_iter().flatten() {
        let (Some(name), Some(start), Some(end)) = (
            edit["path"].as_str(),
            edit["before"].as_str(),
            edit["after"].as_str(),
        ) else {
            continue;
        };
        let chain = verified
            .entry(path_key(name))
            .or_insert((start, start, true));
        chain.2 &= chain.1 == start;
        chain.1 = end;
    }
    for path in before.files.keys().chain(after.files.keys()) {
        let old = before.files.get(path);
        let new = after.files.get(path);
        if old != new
            && !verified
                .get(&path_key(path))
                .is_some_and(|&(start, end, valid)| {
                    valid && old.is_some_and(|h| h == start) && new.is_some_and(|h| h == end)
                })
        {
            after
                .gaps
                .entry(path.clone())
                .or_insert_with(|| "Shared change without verified authorship".into());
        }
    }
}

#[derive(Serialize)]
struct ChangeSet {
    // Apply goes from postimage to preimage, undo goes the other way.
    changes: BTreeMap<String, (Option<String>, Option<String>)>,
    excluded: Paths,
}

fn same_checkout(expected: &State, current: &State) -> Result<()> {
    ensure!(expected.root == current.root && expected.identity == current.identity
        && expected.head == current.head && expected.branch == current.branch
        && expected.index == current.index,
        "Repository, branch, HEAD or index changed. Rewind the conversation without reverting files.");
    Ok(())
}

fn plan(db: &Connection, state: &State, p: &Value) -> Result<ChangeSet> {
    let thread = field(p, "threadId")?;
    let runs = p["runIds"].as_array().context("Missing turns")?;
    ensure!(
        (1..=8).contains(&runs.len()),
        "Restoring files requires retained checkpoints for every turn (up to eight)."
    );
    let mut result = ChangeSet {
        changes: BTreeMap::new(),
        excluded: Paths::new(),
    };
    let mut previous = 0;
    let mut names = Paths::new();
    let mut query =
        db.prepare("SELECT id,before,after FROM turns WHERE root=? AND thread=? AND run=?")?;
    for run in runs {
        let (id, before, after): (i64, String, String) = query.query_row(
            params![state.root.to_string_lossy(), thread, run.as_str().context("Invalid run")?],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        ).context("A turn's checkpoint is missing, expired or incomplete. Use Edit from here to keep files.")?;
        ensure!(id > previous, "Turns out of order.");
        previous = id;
        let before: Snapshot = serde_json::from_str(&before)?;
        let after: Snapshot = serde_json::from_str(&after)?;
        for snap in [&before, &after] {
            ensure!(
                !snap.unstable,
                "Checkout changed during capture. Rewind without reverting files."
            );
            same_checkout(&snap.state, state)?;
            result.excluded.extend(snap.gaps.keys().cloned());
            for row in &snap.state.changes {
                if row.from.is_some()
                    || matches!(row.staged.as_str(), "U" | "T")
                    || matches!(row.unstaged.as_str(), "U" | "T")
                {
                    result.excluded.insert(row.path.clone());
                    result.excluded.extend(row.from.iter().cloned());
                }
            }
        }
        // A change to ignore rules can make an existing file appear to
        // have been created or deleted. Never infer absence in that case.
        let uncertain_ignore = before
            .files
            .keys()
            .chain(after.files.keys())
            .chain(before.gaps.keys())
            .chain(after.gaps.keys())
            .filter(|name| name.rsplit('/').next() == Some(".gitignore"))
            .filter(|name| {
                before.files.get(*name) != after.files.get(*name)
                    || before.gaps.contains_key(*name)
                    || after.gaps.contains_key(*name)
            })
            .filter_map(|name| Path::new(name).parent())
            .collect::<BTreeSet<_>>();
        for path in before
            .files
            .keys()
            .chain(after.files.keys())
            .collect::<BTreeSet<_>>()
        {
            let first = before.files.get(path);
            let last = after.files.get(path);
            if first == last || before.gaps.contains_key(path) || after.gaps.contains_key(path) {
                continue;
            }
            if (first.is_none() || last.is_none())
                && Path::new(path)
                    .ancestors()
                    .skip(1)
                    .any(|folder| uncertain_ignore.contains(folder))
            {
                result.excluded.insert(path.clone());
                continue;
            }
            ensure!(
                files::valid_path(path) && !sensitive(path),
                "Invalid path in checkpoint."
            );
            if let Some((post, _)) = result.changes.get_mut(path) {
                ensure!(
                    post.as_ref() == first,
                    "{path} changed between turns. Other edits have been preserved."
                );
                *post = last.cloned();
            } else {
                ensure!(
                    names.insert(path_key(path)),
                    "Conflicting path names: {path}"
                );
                result
                    .changes
                    .insert(path.clone(), (last.cloned(), first.cloned()));
            }
        }
    }
    result.changes.retain(|_, (from, to)| from != to);
    for path in result.changes.keys() {
        ensure!(
            !result.excluded.contains(path),
            "{path} is not safely covered by all checkpoints."
        );
    }
    Ok(result)
}

fn blob(db: &Connection, key: &str) -> Result<Vec<u8>> {
    let data: Vec<u8> = db.query_row(
        "SELECT data FROM blobs WHERE hash=? AND length(data)<=?",
        params![key, MAX_FILE as i64],
        |row| row.get(0),
    )?;
    ensure!(hash(&data) == key, "Checkpoint bytes failed verification.");
    Ok(data)
}

fn verify(root: &Path, name: &str, key: Option<&str>) -> Result<()> {
    if let Some(key) = key {
        let (file, size) = files::open_regular(root, name)?;
        ensure!(
            cache::stamp(&file).is_some(),
            "Cannot safely restore a linked file."
        );
        ensure!(
            hash(files::read_opened(file, size)?) == key,
            "Contents changed."
        );
    } else {
        // Check existing ancestors too, including dangling links and Windows junctions.
        let mut path = root.to_owned();
        for part in name.split('/') {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e.into()),
                Ok(meta) => ensure!(
                    !files::linked(&meta) && meta.is_dir(),
                    "Path already exists or uses a link."
                ),
            }
        }
        bail!("Directory in place of file.");
    }
    Ok(())
}

fn validate(root: &Path, changes: &ChangeSet, db: &Connection) -> Result<()> {
    if changes.changes.is_empty() {
        return Ok(());
    }
    let mut input = Vec::new();
    for (path, (expected, target)) in &changes.changes {
        verify(root, path, expected.as_deref()).with_context(|| {
            format!("{path} changed after this task's edit. File restore stopped.")
        })?;
        for key in expected.iter().chain(target.iter()) {
            blob(db, key)?;
        }
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    let mut git = program("git", root);
    git.env_remove("GIT_LITERAL_PATHSPECS");
    let (ignored, _) = run_bytes(
        git,
        "git",
        &["check-ignore", "-z", "--no-index", "--stdin"],
        true,
        Some(input),
        MAX_OUTPUT,
    )?;
    ensure!(
        ignored.is_empty(),
        "A file is now ignored by Git. File restore stopped."
    );
    Ok(())
}

fn durable(path: &Path, data: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("Missing recovery directory")?)?;
    let mut file = fs::File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn backup(dir: &Path, root: &Path, changes: &ChangeSet) -> Result<PathBuf> {
    let base = dir.join("recovery");
    fs::create_dir_all(&base)?;
    let folder = base.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&folder)?;
    let mut absent = Vec::new();
    for (path, (expected, _)) in &changes.changes {
        if let Some(key) = expected {
            let data = files::read_path(root, path)?;
            ensure!(
                hash(&data) == *key,
                "{path} changed while preparing a recovery copy."
            );
            durable(&folder.join("files").join(path), &data)?;
        } else {
            absent.push(path);
        }
    }
    durable(
        &folder.join("manifest.json"),
        &serde_json::to_vec_pretty(&json!({
            "root":root,"absent":absent,"changes":changes.changes
        }))?,
    )?;
    Ok(folder)
}

// Move the verified file aside and use no-clobber installation. An edit
// racing a move must survive, even if we have to leave both copies for review.
fn replace(
    db: &Connection,
    root: &Path,
    path: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<()> {
    verify(root, path, from)?;
    let dest = root.join(path);
    let parent = dest.parent().context("Missing parent")?;
    let mut temp = if let Some(key) = to {
        if from.is_none() {
            let mut directory = root.to_owned();
            for part in path.split('/').take(path.matches('/').count()) {
                directory.push(part);
                match fs::create_dir(&directory) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                    Err(e) => return Err(e.into()),
                }
                let meta = fs::symlink_metadata(&directory)?;
                ensure!(
                    !files::linked(&meta) && meta.is_dir(),
                    "Unsupported parent directory."
                );
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&blob(db, key)?)?;
        if from.is_some() {
            temp.as_file()
                .set_permissions(fs::metadata(&dest)?.permissions())?;
        }
        temp.as_file().sync_all()?;
        Some(temp)
    } else {
        None
    };

    let Some(expected) = from else {
        temp.take()
            .context("Missing replacement")?
            .persist_noclobber(&dest)?;
        return Ok(());
    };
    let aside = parent.join(format!(".zero-{}.bak", uuid::Uuid::new_v4()));
    fs::rename(&dest, &aside)?;
    let result = (|| -> Result<()> {
        let name = aside
            .strip_prefix(root)?
            .to_str()
            .context("Invalid backup name")?
            .replace('\\', "/");
        verify(root, &name, Some(expected))?;
        if let Some(temp) = temp {
            temp.persist_noclobber(&dest)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        fs::hard_link(&aside, &dest).with_context(|| {
            format!(
                "Conflict during restore. Inspect {} and {}. {e}",
                aside.display(),
                dest.display()
            )
        })?;
        fs::remove_file(aside)?;
        return Err(e);
    }
    // The operation is committed, even if a scanner holds the backup open.
    if let Err(error) = fs::remove_file(&aside) {
        tracing::warn!(?error, ?aside, "Additional restore backup remains");
    }
    Ok(())
}

fn apply(db: &Connection, root: &Path, current: &State, changes: &ChangeSet) -> Result<()> {
    let mut completed = Vec::new();
    let result = (|| -> Result<()> {
        same_checkout(current, &state(root)?)?;
        for (path, (from, to)) in &changes.changes {
            replace(db, root, path, from.as_deref(), to.as_deref())
                .with_context(|| format!("Failed to restore {path}"))?;
            completed.push(path);
        }
        same_checkout(current, &state(root)?)?;
        for (path, (_, to)) in &changes.changes {
            verify(root, path, to.as_deref())
                .with_context(|| format!("Conflict verifying {path}"))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        let mut conflicts = Vec::new();
        for path in completed.into_iter().rev() {
            let (from, to) = &changes.changes[path];
            if replace(db, root, path, to.as_deref(), from.as_deref()).is_err() {
                conflicts.push(path.as_str());
            }
        }
        ensure!(
            conflicts.is_empty(),
            "{e:#} Some files need manual recovery: {}",
            conflicts.join(", ")
        );
        return Err(e);
    }
    Ok(())
}

pub(in crate::git) fn rewind(
    dir: &Path,
    db: &Connection,
    root: &Path,
    action: &str,
    p: &Value,
) -> Result<Value> {
    let current = state(root)?;
    let undo = action == "rewindUndo";
    let mut changes = plan(db, &current, p)?;
    let token = hash(serde_json::to_vec(&(
        &p["threadId"],
        &p["runIds"],
        &current.identity,
        &current.head,
        &current.branch,
        &current.index,
        &changes,
    ))?);
    let inverse = hash(format!("undo:{token}"));
    if undo {
        for (from, to) in changes.changes.values_mut() {
            std::mem::swap(from, to);
        }
    }
    let paths: Vec<_> = changes.changes.keys().collect();
    let deleted: Vec<_> = changes
        .changes
        .iter()
        .filter_map(|(path, (_, to))| to.is_none().then_some(path))
        .collect();
    let created: Vec<_> = changes
        .changes
        .iter()
        .filter_map(|(path, (from, _))| from.is_none().then_some(path))
        .collect();
    let mut output = json!({"token":token,"paths":paths,"created":created,"deleted":deleted,"excluded":changes.excluded.len(),"recovery":null});
    if action != "rewindPreview" {
        ensure!(
            field(p, "token")? == if undo { &inverse } else { &token },
            "Rewind preview changed. Review it again."
        );
    }
    validate(root, &changes, db)?;
    if action != "rewindPreview" {
        if !undo {
            output["token"] = json!(inverse);
        }
        if !changes.changes.is_empty() {
            let recovery = backup(dir, root, &changes)?;
            output["recovery"] = json!(recovery);
            apply(db, root, &current, &changes).with_context(|| {
                format!("Restore stopped. Recovery files: {}", recovery.display())
            })?;
        }
    }
    Ok(output)
}
