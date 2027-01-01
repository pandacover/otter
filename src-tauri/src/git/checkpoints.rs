//! T3 checkpoint commits live outside the user's branch history. A turn's
//! first ref also carries the run ID used by the session journal.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;

mod rewind;
pub(super) use rewind::rewind;
#[cfg(test)]
mod tests;

const DIFF_LIMIT: usize = 10_000_000;

fn scope(thread: &str) -> String {
    // IdAllocator.joinId uses encodeURIComponent on individual parts.
    let mut encoded = String::new();
    for byte in thread.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    let digest = hash(format!("checkpoint-scope:thread:{encoded}:name:root"));
    let key = URL_SAFE_NO_PAD.encode(&digest[..32]);
    format!("refs/t3/orchestration-v2/checkpoints/{key}")
}

struct Turn {
    id: u64,
    run: String,
    started: String,
    head: String,
    before: String,
    tree: String,
    mark: Option<(u64, usize)>,
    adjusted: Option<String>,
    after: Option<String>,
}

impl Turn {
    fn baseline(&self) -> &str {
        self.adjusted.as_deref().unwrap_or(&self.before)
    }
}

// The journal identifies runs, not ordinals. Keep the initial baseline at
// ordinal/0 and a separate start for later turns so an edit between turns
// never changes the preceding turn's result.
fn history(root: &Path, scope: &str) -> Result<BTreeMap<u64, Turn>> {
    let prefix = format!("{scope}/ordinal/");
    let refs = git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(parent)%00%(creatordate:iso8601-strict)%00%(tree)%00%(contents)%00",
            &prefix,
        ],
    )?;
    let mut turns = BTreeMap::new();
    let mut ends = BTreeMap::new();
    let mut fields = refs.trim_end_matches(['\n', '\r']).split_terminator('\0');
    while let Some(name) = fields.next() {
        let name = name
            .trim_start()
            .strip_prefix(&prefix)
            .context("Invalid checkpoint ref")?;
        let oid = fields.next().context("Missing checkpoint commit")?;
        let parents = fields.next().context("Missing checkpoint parents")?;
        let date = fields.next().context("Missing checkpoint date")?;
        let tree = fields.next().context("Missing checkpoint tree")?;
        let message = fields.next().context("Missing checkpoint message")?;
        let start = if name == "0" {
            Some("1")
        } else {
            name.strip_suffix("-start")
        };
        let Some(start) = start else {
            if let Ok(id) = name.parse::<u64>() {
                ends.insert(
                    id,
                    (
                        oid.to_owned(),
                        parents.split_whitespace().nth(1).map(str::to_owned),
                    ),
                );
            }
            continue;
        };
        let Some(run) = message.lines().find_map(|s| s.strip_prefix("T3-Run-Id: ")) else {
            continue;
        };
        let id = start.parse::<u64>()?;
        turns.insert(
            id,
            Turn {
                id,
                run: String::from_utf8(URL_SAFE_NO_PAD.decode(run)?)?,
                started: date.to_owned(),
                head: parents
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                before: oid.to_owned(),
                tree: tree.into(),
                mark: message.lines().find_map(|line| {
                    let (at, count) = line.strip_prefix("T3-Head-Moved-At: ")?.split_once(' ')?;
                    Some((at.parse().ok()?, count.parse().ok()?))
                }),
                adjusted: None,
                after: None,
            },
        );
    }
    for (id, turn) in &mut turns {
        if let Some((end, adjusted)) = ends.remove(id) {
            turn.after = Some(end);
            turn.adjusted = adjusted;
        }
    }
    Ok(turns)
}

fn checkpoint_git(root: &Path) -> Command {
    let mut cmd = program("git", root);
    cmd.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsync=objects,reference",
        "-c",
        "core.fsyncMethod=fsync",
        "-c",
        "core.splitIndex=false",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "submodule.recurse=false",
    ]);
    #[cfg(any(windows, target_os = "macos"))]
    cmd.args(["-c", "core.fsyncMethod=batch"]);
    #[cfg(windows)]
    cmd.args(["-c", "core.longpaths=true"]);
    cmd
}

fn plumbing(cmd: Command, args: &[&str], input: Option<Vec<u8>>) -> Result<String> {
    let (bytes, _) = run_bytes(cmd, "git", args, false, input, MAX_OUTPUT)?;
    Ok(String::from_utf8(bytes)?
        .trim_end_matches(['\n', '\r'])
        .into())
}

struct Index {
    folder: tempfile::TempDir,
}

impl Index {
    fn new() -> Result<Self> {
        Ok(Self {
            folder: tempfile::tempdir()?,
        })
    }

    fn run(&self, root: &Path, args: &[&str], input: Option<Vec<u8>>) -> Result<String> {
        let mut cmd = checkpoint_git(root);
        cmd.env("GIT_INDEX_FILE", self.folder.path().join("index"));
        plumbing(cmd, args, input)
    }

    fn snapshot(&self, root: &Path, head: &str) -> Result<String> {
        if !head.is_empty() {
            self.run(root, &["read-tree", head], None)?;
        }
        // Staged additions made with add -f are tracked even when ignored.
        // Seed them before staging current bytes, including later deletions.
        let tracked = git(
            root,
            &[
                "ls-files",
                "--cached",
                "--ignored",
                "--exclude-standard",
                "--stage",
                "-z",
            ],
        )?;
        if !tracked.is_empty() {
            self.run(
                root,
                &["update-index", "-z", "--index-info"],
                Some(tracked.into_bytes()),
            )?;
        }
        self.run(root, &["add", "-A"], None)?;
        self.run(root, &["write-tree"], None)
    }
}

struct HeadMove {
    to: String,
    at: u64,
    switched: bool,
}

fn head_moves(root: &Path) -> Vec<HeadMove> {
    git(
        root,
        &[
            "-c",
            "log.showSignature=false",
            "log",
            "--walk-reflogs",
            "-n",
            "512",
            "--date=unix",
            "--format=%H %gd %gs",
            "HEAD",
            "--",
        ],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|line| {
        let (to, tail) = line.split_once(" HEAD@{")?;
        let (at, reason) = tail.split_once("} ")?;
        Some(HeadMove {
            to: to.to_owned(),
            at: at.parse().ok()?,
            switched: reason.starts_with("checkout: moving from "),
        })
    })
    .collect()
}

// Reapply only branch switches to the dirty baseline. A reset or a commit
// made by the turn must still appear in the comparison.
fn switch_baseline(
    root: &Path,
    reference: &str,
    turn: &Turn,
    moves: &[HeadMove],
) -> Result<Option<String>> {
    let Some((at, count)) = turn.mark else {
        return Ok(None);
    };
    let Some(oldest) = moves.iter().rposition(|m| m.at == at) else {
        return Ok(None);
    };
    let Some(since) = (oldest + 1).checked_sub(count) else {
        return Ok(None);
    };
    if oldest == 511 || since >= moves.len() || moves[since].to != turn.head {
        return Ok(None);
    }
    let mut landed = None;
    let index = Index::new()?;
    for i in (0..since).rev() {
        let from = &moves[i + 1].to;
        let to = &moves[i].to;
        if !moves[i].switched || from == to {
            continue;
        }
        if landed.is_none() {
            index.run(root, &["read-tree", &turn.before], None)?;
        }
        let delta = git(
            root,
            &[
                "-c",
                "core.quotePath=true",
                "diff-tree",
                "-r",
                "--no-renames",
                "--no-abbrev",
                "--no-commit-id",
                "--raw",
                from,
                to,
                "--",
            ],
        )?;
        let mut entries = Vec::new();
        for line in delta.lines() {
            let (meta, path) = line.split_once('\t').context("Missing checkout path")?;
            let fields: Vec<_> = meta.split_whitespace().collect();
            ensure!(fields.len() == 5, "Invalid checkout diff");
            if fields[0] != ":160000" && fields[1] != "160000" {
                writeln!(entries, "{} {}\t{path}", fields[1], fields[3])?;
            }
        }
        if !entries.is_empty() {
            index.run(root, &["update-index", "--index-info"], Some(entries))?;
        }
        landed = Some(to);
    }
    let Some(landed) = landed else {
        return Ok(None);
    };
    let tree = index.run(root, &["write-tree"], None)?;
    if tree == turn.tree {
        return Ok(None);
    }
    let message = format!("t3 checkpoint turn start ref={reference}");
    let mut cmd = identity(root);
    cmd.env("GIT_COMMITTER_DATE", &turn.started);
    plumbing(
        cmd,
        &[
            "commit-tree",
            &tree,
            "-p",
            landed,
            "-p",
            &turn.before,
            "-m",
            &message,
        ],
        None,
    )
    .map(Some)
}

fn identity(root: &Path) -> Command {
    let mut cmd = checkpoint_git(root);
    for role in ["AUTHOR", "COMMITTER"] {
        cmd.env(format!("GIT_{role}_NAME"), "T3 Code");
        cmd.env(
            format!("GIT_{role}_EMAIL"),
            "t3code@users.noreply.github.com",
        );
    }
    cmd
}

fn publish(
    root: &Path,
    reference: &str,
    head: &str,
    tree: &str,
    run: Option<&str>,
    previous: Option<&Turn>,
) -> Result<()> {
    let moves = if head.is_empty() {
        Vec::new()
    } else {
        head_moves(root)
    };
    let mut message = format!(
        "t3 checkpoint ref={reference}\n\nT3-Captured-At: {}",
        Utc::now().timestamp_millis()
    );
    let mut adjusted = None;
    if let Some(last) = moves.first().filter(|m| m.to == head) {
        let count = moves.iter().filter(|m| m.at == last.at).count();
        message.push_str(&format!("\nT3-Head-Moved-At: {} {count}", last.at));
        if let Some(turn) = previous {
            adjusted = switch_baseline(root, reference, turn, &moves)?;
        }
    }
    if let Some(run) = run {
        message.push_str(&format!("\nT3-Run-Id: {}", URL_SAFE_NO_PAD.encode(run)));
    }
    let mut args = vec!["commit-tree", tree];
    if !head.is_empty() {
        args.extend(["-p", head]);
    }
    if let Some(start) = &adjusted {
        args.extend(["-p", start]);
    }
    args.extend(["-m", &message]);
    let commit = plumbing(identity(root), &args, None)?;
    // Do not follow a symbolic ref or replace another writer's checkpoint.
    plumbing(
        checkpoint_git(root),
        &["update-ref", "--no-deref", reference, &commit, ""],
        None,
    )?;
    Ok(())
}

pub(super) fn capture(root: &Path, action: &str, p: &Value) -> Result<Value> {
    let scope = scope(field(p, "threadId")?);
    let run = field(p, "runId")?;
    let start = action == "before";
    let result = (|| -> Result<_> {
        let checkout = super::checkout(root)?;
        let turns = history(root, &scope)?;
        let existing = turns.values().find(|t| t.run == run);
        let id = if start {
            ensure!(existing.is_none(), "This turn already has a checkpoint.");
            turns
                .keys()
                .next_back()
                .copied()
                .unwrap_or_default()
                .checked_add(1)
                .context("Invalid checkpoint ordinal")?
        } else {
            let turn = existing.context("Checkpoint baseline unavailable.")?;
            ensure!(turn.after.is_none(), "This turn is already complete.");
            turn.id
        };
        let name = match (start, id) {
            (true, 1) => "0".into(),
            (true, _) => format!("{id}-start"),
            (false, _) => id.to_string(),
        };
        let reference = format!("{scope}/ordinal/{name}");
        let tree = Index::new()?.snapshot(root, &checkout.1)?;
        ensure!(super::checkout(root)? == checkout, "{GAP}");
        publish(
            root,
            &reference,
            &checkout.1,
            &tree,
            start.then_some(run),
            existing,
        )?;
        Ok(json!({"available":true,"id":id,"ref":reference,"warnings":[]}))
    })();
    // A plain folder or a failed capture must not prevent the session from running.
    Ok(result.unwrap_or_else(|e| json!({"available":false,"warnings":[format!("{e:#}")]})))
}

fn binary_format(path: &str) -> bool {
    let Some((_, ext)) = path.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "pdf"
            | "zip"
            | "jar"
            | "tar"
            | "gz"
            | "tgz"
            | "dmg"
            | "sqlite"
            | "sqlite3"
            | "docx"
            | "xlsx"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "epub"
            | "ttf"
            | "otf"
            | "woff"
            | "woff2"
            | "apng"
            | "avif"
            | "bmp"
            | "heic"
            | "heif"
            | "gif"
            | "ico"
            | "jfif"
            | "jpeg"
            | "jpg"
            | "png"
            | "tif"
            | "tiff"
            | "webp"
            | "avi"
            | "m2t"
            | "m2ts"
            | "m4v"
            | "mkv"
            | "mov"
            | "mp4"
            | "ogv"
            | "webm"
            | "mp3"
            | "wav"
            | "wave"
            | "ogg"
            | "oga"
            | "flac"
            | "aac"
            | "m4a"
            | "m4b"
            | "m4r"
            | "opus"
            | "aiff"
            | "webm-audio"
            | "weba"
    )
}

fn numstat(raw: &str) -> Result<Vec<Value>> {
    let mut records = raw.split_terminator('\0');
    let mut files = Vec::new();
    while let Some(record) = records.next() {
        let mut parts = record.splitn(3, '\t');
        let added = parts.next().context("Missing additions")?;
        let removed = parts.next().context("Missing deletions")?;
        let mut path = parts.next().context("Missing file")?;
        let mut file = json!({});
        if path.is_empty() {
            file["previousPath"] = json!(records.next().context("Missing rename source")?);
            path = records.next().context("Missing rename destination")?;
        }
        let binary = added == "-" || binary_format(path);
        file["path"] = json!(path);
        file["additions"] = json!(if binary { 0 } else { added.parse::<u64>()? });
        file["deletions"] = json!(if binary { 0 } else { removed.parse::<u64>()? });
        files.push(file);
    }
    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(files)
}

struct Range {
    from: String,
    to: String,
    ignore_whitespace: bool,
}

impl Range {
    fn select(turns: &BTreeMap<u64, Turn>, root: &Path, p: &Value) -> Result<(Self, u64)> {
        let id = p["toTurnCount"]
            .as_u64()
            .or_else(|| p["id"].as_u64())
            .context("Choose a turn")?;
        let turn = turns
            .get(&id)
            .context("Checkpoint unavailable. Refresh turn history.")?;
        let to = match &turn.after {
            Some(end) => end.clone(),
            None => Index::new()?.snapshot(root, &checkout(root)?.1)?,
        };
        let from = match p["fromTurnCount"].as_u64() {
            Some(start) if start > id => bail!("Invalid checkpoint range"),
            Some(start) if start == id => to.clone(),
            Some(0) if id > 1 => turns.get(&1).context("Missing baseline")?.before.clone(),
            Some(start) if start + 1 < id => turns
                .get(&start)
                .and_then(|t| t.after.clone())
                .context("Missing start checkpoint")?,
            _ => turn.baseline().to_owned(),
        };
        Ok((
            Self {
                from,
                to,
                ignore_whitespace: p["ignoreWhitespace"] != false,
            },
            id,
        ))
    }

    fn compare(&self, root: &Path, format: &str, paths: &[&str]) -> Result<String> {
        let mut args = vec![
            "-c",
            "diff.relative=false",
            "-c",
            "diff.suppressBlankEmpty=false",
            "diff",
            format,
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        if format != "--patch" {
            args.push("-z");
        }
        if self.ignore_whitespace {
            args.push("--ignore-all-space");
        }
        args.extend([self.from.as_str(), self.to.as_str(), "--"]);
        args.extend_from_slice(paths);
        let (out, _) = run_bytes(program("git", root), "git", &args, false, None, DIFF_LIMIT)?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn files(&self, root: &Path) -> Result<Vec<Value>> {
        numstat(&self.compare(root, "--numstat", &[])?)
    }
}

pub(super) fn diff(root: &Path, p: &Value) -> Result<(String, String)> {
    let name = field(p, "path")?;
    let turns = history(root, &scope(field(p, "threadId")?))?;
    let (range, id) = Range::select(&turns, root, p)?;
    if turns[&id].after.is_none() {
        ensure!(p["mode"] == "live" && p["liveHash"] == range.to, "{GAP}");
    }
    let rows = range.files(root)?;
    let row = rows.iter().find(|row| row["path"] == name).context(GAP)?;
    let mut paths = vec![name];
    if let Some(old) = row["previousPath"].as_str() {
        paths.push(old);
    }
    let mut patch = range.compare(root, "--patch", &paths)?;
    if binary_format(name) {
        if let Some((header, rest)) = patch.split_once("\n--- ") {
            if !header
                .lines()
                .any(|l| l.ends_with(" 120000") || l.ends_with(" 160000"))
            {
                if let Some((old, new)) = rest.split_once("\n+++ ") {
                    let new = new.lines().next().unwrap_or_default();
                    patch = format!("{header}\nBinary files {old} and {new} differ\n");
                }
            }
        }
    }
    Ok((range.to, patch))
}

pub(super) fn review(root: &Path, action: &str, p: &Value) -> Result<Value> {
    let turns = history(root, &scope(field(p, "threadId")?))?;
    if matches!(action, "history" | "summaries") {
        let mut entries = Vec::new();
        for turn in turns.values().rev() {
            let mut item = json!({
                "id":turn.id, "runId":turn.run, "started":turn.started, "complete":turn.after.is_some()
            });
            if action == "summaries" {
                if let Some(end) = &turn.after {
                    let range = Range {
                        from: turn.baseline().to_owned(),
                        to: end.clone(),
                        ignore_whitespace: p["ignoreWhitespace"] != false,
                    };
                    let files = range.files(root)?;
                    item["count"] = json!(files.len());
                    item["limited"] = json!(false);
                    item["files"] = Value::Array(files);
                }
            }
            entries.push(item);
        }
        return Ok(Value::Array(entries));
    }
    let (range, id) = Range::select(&turns, root, p)?;
    let turn = &turns[&id];
    let mut rows = range.files(root)?;
    let status = range.compare(root, "--name-status", &[])?;
    let mut fields = status.split_terminator('\0');
    let mut kinds = BTreeMap::new();
    while let Some(status) = fields.next() {
        let kind = status.get(..1).context("Invalid checkpoint change")?;
        if matches!(kind, "R" | "C") {
            fields.next().context("Missing source path")?;
        }
        kinds.insert(fields.next().context("Missing changed path")?, kind);
    }
    for row in &mut rows {
        let name = field(row, "path")?;
        let kind = kinds.get(name).copied().unwrap_or("M");
        row["kind"] = json!(kind);
        if turn.after.is_none() {
            row["liveHash"] = json!(range.to);
        }
    }
    Ok(json!({
        "initial":[], "head":turn.head, "rows":rows, "excluded":0, "gaps":{},
        "complete":turn.after.is_some(), "unstable":false
    }))
}
