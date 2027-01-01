//! A rewind only touches files in the requested turns. Git reads the current
//! worktree into a scratch index and restores from the planned tree. The real
//! index, branch, ignored files and unrelated work remain in place.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Entry {
    mode: String,
    oid: String,
}

impl Entry {
    fn present(&self) -> bool {
        self.mode != "000000"
    }
}

type Changes = BTreeMap<String, (Entry, Entry)>;

fn changes(root: &Path, from: &str, to: &str) -> Result<Changes> {
    let raw = git(
        root,
        &[
            "-c",
            "diff.relative=false",
            "diff-tree",
            "-r",
            "--raw",
            "--no-commit-id",
            "--no-renames",
            "--no-abbrev",
            "--ignore-submodules=none",
            "-z",
            from,
            to,
            "--",
        ],
    )?;
    let mut fields = raw.split_terminator('\0');
    let mut result = Changes::new();
    while let Some(header) = fields.next() {
        let parts: Vec<_> = header
            .strip_prefix(':')
            .context("Invalid tree diff")?
            .split_whitespace()
            .collect();
        ensure!(parts.len() == 5, "Invalid tree diff");
        let path = fields.next().context("Missing tree path")?;
        result.insert(
            path.into(),
            (
                Entry {
                    mode: parts[0].into(),
                    oid: parts[2].into(),
                },
                Entry {
                    mode: parts[1].into(),
                    oid: parts[3].into(),
                },
            ),
        );
    }
    Ok(result)
}

fn plan(root: &Path, scope: &str, p: &Value) -> Result<(Changes, Paths)> {
    let runs = p["runIds"].as_array().context("Missing turns")?;
    ensure!(!runs.is_empty(), "Choose at least one turn.");
    let turns = history(root, scope)?;
    let mut previous = 0;
    let mut result = Changes::new();
    let mut excluded = Paths::new();
    for run in runs {
        let turn = turns
            .values()
            .find(|t| run.as_str() == Some(t.run.as_str()))
            .context("Missing turn checkpoint.")?;
        ensure!(turn.id > previous, "Turns out of order.");
        previous = turn.id;
        let end = turn
            .after
            .as_deref()
            .context("Incomplete turn checkpoint.")?;
        let delta = changes(root, turn.baseline(), end)?;
        // A newly visible file may have been present, but ignored, at the start.
        let rules: Vec<_> = delta
            .keys()
            .map(Path::new)
            .filter(|path| path.file_name().is_some_and(|n| n == ".gitignore"))
            .filter_map(Path::parent)
            .collect();
        for (path, (before, after)) in &delta {
            ensure!(files::valid_path(path), "Invalid checkpoint path.");
            ensure!(
                [before, after]
                    .iter()
                    .all(|e| matches!(e.mode.as_str(), "000000" | "100644" | "100755")),
                "Cannot safely rewind a link or nested repository at {path}."
            );
            if before.present() != after.present()
                && rules.iter().any(|dir| Path::new(path).starts_with(dir))
            {
                excluded.insert(path.clone());
                continue;
            }
            if let Some((expected, _)) = result.get_mut(path) {
                ensure!(*expected == *before, "{path} changed between turns.");
                *expected = after.clone();
            } else {
                result.insert(path.clone(), (after.clone(), before.clone()));
            }
        }
    }
    result.retain(|_, (a, b)| a != b);
    ensure!(
        !result.keys().any(|path| excluded.contains(path)),
        "Ignore rules changed between turns."
    );
    Ok((result, excluded))
}

fn check_paths(root: &Path, plan: &Changes) -> Result<()> {
    let mut names = Paths::new();
    for (name, (from, _)) in plan {
        #[cfg(windows)]
        let key = name.to_lowercase();
        #[cfg(not(windows))]
        let key = name.clone();
        ensure!(names.insert(key), "Conflicting paths in checkpoint.");
        let mut path = root.to_owned();
        let mut present = true;
        let mut parts = name.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(meta) => {
                    ensure!(
                        !files::linked(&meta),
                        "Cannot restore through a link at {name}."
                    );
                    if parts.peek().is_some() {
                        ensure!(meta.is_dir() && !path.join(".git").try_exists()?, "{GAP}");
                    } else {
                        ensure!(meta.is_file(), "{GAP}");
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    present = false;
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
        ensure!(present == from.present(), "{name} changed after this turn.");
    }
    Ok(())
}

// Build a target that differs from the live worktree only at the selected
// paths. Comparing the complete delta verifies both modes and blob IDs.
fn target(root: &Path, index: &Index, current: &str, plan: &Changes) -> Result<String> {
    check_paths(root, plan)?;
    let mut entries = Vec::new();
    for (path, (_, to)) in plan {
        let mode = if to.present() { &to.mode[..] } else { "0" };
        write!(entries, "{mode} {}\t{path}\0", to.oid)?;
    }
    index.run(root, &["update-index", "-z", "--index-info"], Some(entries))?;
    let tree = index.run(root, &["write-tree"], None)?;
    ensure!(changes(root, current, &tree)? == *plan, "{GAP}");
    Ok(tree)
}

fn restore(root: &Path, current: &str, tree: &str, plan: &Changes) -> Result<()> {
    let index = Index::new()?;
    index.run(root, &["read-tree", current], None)?;
    let mut paths = Vec::new();
    for path in plan.keys() {
        paths.extend_from_slice(path.as_bytes());
        paths.push(0);
    }
    check_paths(root, plan)?;
    index.run(
        root,
        &[
            "restore",
            "--source",
            tree,
            "--worktree",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ],
        Some(paths),
    )?;
    // Git may warn and exit successfully when a file is locked.
    let actual = index.snapshot(root, &checkout(root)?.1)?;
    let remaining = changes(root, &actual, tree)?;
    ensure!(
        !remaining.keys().any(|p| plan.contains_key(p)),
        "Incomplete file restore."
    );
    Ok(())
}

fn discard(root: &Path, reference: &str, expected: &str) -> Result<()> {
    plumbing(
        checkpoint_git(root),
        &["update-ref", "--no-deref", "-d", reference, expected],
        None,
    )?;
    Ok(())
}

// Run only once the session transaction has committed. A failed transaction
// still needs all these refs for rewindUndo. Check old OIDs atomically.
fn commit(root: &Path, scope: &str, p: &Value) -> Result<Value> {
    let runs = p["runIds"].as_array().context("Missing removed runs")?;
    let mut input = Vec::new();
    for turn in history(root, scope)?.into_values() {
        if !runs
            .iter()
            .any(|run| run.as_str() == Some(turn.run.as_str()))
        {
            continue;
        }
        let id = turn.id;
        let start = if id == 1 {
            "0".into()
        } else {
            format!("{id}-start")
        };
        writeln!(
            input,
            "option no-deref\ndelete {scope}/ordinal/{start} {}",
            turn.before
        )?;
        if let Some(end) = turn.after {
            writeln!(input, "option no-deref\ndelete {scope}/ordinal/{id} {end}")?;
        }
    }
    if let Some(oid) = p["commit"].as_str() {
        ensure!(
            matches!(oid.len(), 40 | 64) && oid.bytes().all(|c| c.is_ascii_hexdigit()),
            "{GAP}"
        );
        let key = hash(field(p, "token")?);
        writeln!(
            input,
            "option no-deref\ndelete {scope}/pre-rewind-{} {oid}",
            &key[..32]
        )?;
    }
    if !input.is_empty() {
        plumbing(
            checkpoint_git(root),
            &["update-ref", "--stdin"],
            Some(input),
        )?;
    }
    Ok(Value::Null)
}

pub(in crate::git) fn rewind(root: &Path, action: &str, p: &Value) -> Result<Value> {
    let scope = scope(field(p, "threadId")?);
    if action == "rewindCommit" {
        return commit(root, &scope, p);
    }
    let state = state(root)?;
    let lock = line(root, &["rev-parse", "--git-path", "index.lock"])?;
    ensure!(!root.join(lock).try_exists()?, "Git's index is locked.");
    ensure!(
        git(root, &["ls-files", "--unmerged", "-z"])?.is_empty(),
        "Resolve merge conflicts first."
    );
    let (mut plan, excluded) = plan(root, &scope, p)?;
    let token = hash(serde_json::to_vec(&(
        &scope,
        &p["runIds"],
        &state.identity,
        &state.branch,
        &state.head,
        &state.index,
        &plan,
        &excluded,
    ))?);
    let undo = action == "rewindUndo";
    let inverse = hash(format!("undo:{token}"));
    if action != "rewindPreview" {
        ensure!(
            field(p, "token")? == if undo { &inverse } else { &token },
            "{GAP}"
        );
    }
    if undo {
        for (from, to) in plan.values_mut() {
            std::mem::swap(from, to);
        }
    }
    let paths: Vec<_> = plan.keys().collect();
    let deleted: Vec<_> = plan
        .iter()
        .filter_map(|(p, (_, to))| (!to.present()).then_some(p))
        .collect();
    let created: Vec<_> = plan
        .iter()
        .filter_map(|(p, (from, _))| (!from.present()).then_some(p))
        .collect();
    let mut output = json!({
        "token":token, "paths":paths, "deleted":deleted, "created":created,
        "excluded":excluded.len(), "recovery":null
    });
    if plan.is_empty() {
        return Ok(output);
    }
    let index = Index::new()?;
    let current = index.snapshot(root, &state.head)?;
    let tree = target(root, &index, &current, &plan)?;
    if action == "rewindPreview" {
        return Ok(output);
    }
    let reference = format!("{scope}/pre-rewind-{}", &hash(&inverse)[..32]);
    if !undo {
        publish(root, &reference, &state.head, &current, None, None)?;
    }
    let commit = line(root, &["rev-parse", "--verify", &reference])?;
    if super::super::state(root)? != state || Index::new()?.snapshot(root, &state.head)? != current
    {
        if !undo {
            discard(root, &reference, &commit)?;
        }
        bail!("{GAP}");
    }
    if let Err(error) = restore(root, &current, &tree, &plan) {
        // Compensate only completed writes. A concurrent edit must survive.
        let repair = (|| -> Result<()> {
            let live = Index::new()?.snapshot(root, &state.head)?;
            let mut revert = changes(root, &live, &current)?;
            revert.retain(|p, _| plan.contains_key(p));
            ensure!(
                revert
                    .iter()
                    .all(|(p, (a, b))| plan[p].0 == *b && plan[p].1 == *a),
                "{GAP}"
            );
            if !revert.is_empty() {
                restore(root, &live, &current, &revert)?;
            }
            if !undo {
                discard(root, &reference, &commit)?;
            }
            Ok(())
        })();
        repair
            .with_context(|| format!("{error:#} Check the pre-rewind checkpoint {reference}."))?;
        return Err(error);
    }
    if undo {
        discard(root, &reference, &commit)?;
    } else {
        output["token"] = json!(inverse);
        output["recovery"] = json!(reference);
        output["commit"] = json!(commit);
    }
    Ok(output)
}
