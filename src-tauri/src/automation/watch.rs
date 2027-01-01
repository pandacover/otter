//! Read-only PR polling. No repository command, shell, webhook or write endpoint.
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    env,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const INTERVAL: i64 = 120;
const GAP: i64 = 5;
const MAX_ERRORS: i64 = 4;
const MAX_BYTES: u64 = 1024 * 1024;
const PREFIX: &str = "https://github.com/";

pub(super) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS pr_watches(
           id TEXT PRIMARY KEY, project TEXT NOT NULL, thread TEXT NOT NULL, url TEXT NOT NULL,
           next_at INTEGER, state TEXT NOT NULL DEFAULT 'watching', head TEXT NOT NULL DEFAULT '',
           detail TEXT NOT NULL DEFAULT 'Waiting for the first check', errors INTEGER NOT NULL DEFAULT 0,
           lease TEXT, UNIQUE(project,thread,url)
         );
         CREATE INDEX IF NOT EXISTS pr_due ON pr_watches(next_at);
         CREATE TABLE IF NOT EXISTS pr_alerts(
           watch TEXT NOT NULL REFERENCES pr_watches(id) ON DELETE CASCADE,
           head TEXT NOT NULL, check_key TEXT NOT NULL, PRIMARY KEY(watch,head,check_key)
         );
         CREATE TABLE IF NOT EXISTS pr_status(
           watch TEXT PRIMARY KEY REFERENCES pr_watches(id) ON DELETE CASCADE,
           title TEXT NOT NULL, comments INTEGER NOT NULL, reviews INTEGER NOT NULL,
           conflict INTEGER NOT NULL, checks TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS pr_throttle(id INTEGER PRIMARY KEY, until_at INTEGER NOT NULL);
         INSERT OR IGNORE INTO pr_throttle VALUES(1,0);",
    )?;
    Ok(())
}

pub(super) fn list(db: &Connection, project: &str) -> Result<Value> {
    let mut stmt = db.prepare(
        "SELECT id,url,thread,next_at,state,head,detail,title,checks,conflict FROM pr_watches
         LEFT JOIN pr_status ON watch=id WHERE project=? ORDER BY next_at IS NULL,pr_watches.rowid DESC",
    )?;
    let rows = stmt.query_map([project], |row| {
        Ok(json!({
            "id":row.get::<_,String>(0)?, "url":row.get::<_,String>(1)?,
            "threadId":row.get::<_,String>(2)?, "next":row.get::<_,Option<i64>>(3)?,
            "state":row.get::<_,String>(4)?, "head":row.get::<_,String>(5)?,
            "detail":row.get::<_,String>(6)?, "title":row.get::<_,Option<String>>(7)?,
            "checks":row.get::<_,Option<String>>(8)?, "conflict":row.get::<_,Option<bool>>(9)?
        }))
    })?;
    Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
}

fn canonical(url: &str) -> Result<String> {
    let err = "Use a GitHub PR link like https://github.com/owner/repository/pull/42";
    let path = url.trim().strip_prefix(PREFIX).context(err)?;
    let mut parts = path.strip_suffix('/').unwrap_or(path).split('/');
    let owner = parts.next().context(err)?;
    let repo = parts.next().context(err)?;
    ensure!(parts.next() == Some("pull"), err);
    let number = parts.next().context(err)?;
    ensure!(
        parts.next().is_none()
            && (1..=39).contains(&owner.len())
            && !owner.starts_with('-')
            && !owner.ends_with('-')
            && owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && (1..=100).contains(&repo.len())
            && !matches!(repo, "." | "..")
            && repo
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            && number.bytes().all(|c| c.is_ascii_digit())
            && !number.starts_with('0')
            && number.parse::<i32>().is_ok(),
        err
    );
    Ok(format!("{PREFIX}{owner}/{repo}/pull/{number}").to_ascii_lowercase())
}

pub(super) fn add(db: &Connection, project: &str, thread: &str, url: &str, now: i64) -> Result<()> {
    ensure!(!thread.trim().is_empty(), "Choose a thread for PR alerts");
    let url = canonical(url)?;
    let saved = db.execute(
        "INSERT INTO pr_watches(id,project,thread,url,next_at)
         SELECT ?1,?2,?3,?4,?5 WHERE (SELECT COUNT(*) FROM pr_watches WHERE next_at IS NOT NULL)<20
         ON CONFLICT(project,thread,url) DO UPDATE SET next_at=?5,state='watching',errors=0,
         detail='Checking again' WHERE state='paused'",
        params![Uuid::new_v4().to_string(), project, thread, url, now],
    )?;
    ensure!(
        saved == 1,
        "This thread already has that PR or all 20 watch slots are in use"
    );
    Ok(())
}

pub(super) fn remove(db: &Connection, project: &str, id: &str) -> Result<()> {
    // The surrounding settings transaction also writes the activity record.
    let removed = db.execute(
        "DELETE FROM pr_watches WHERE project=? AND id=?",
        params![project, id],
    )?;
    ensure!(removed == 1, "This PR watch no longer exists");
    Ok(())
}

pub(super) fn next(db: &Connection) -> Result<Option<i64>> {
    Ok(db.query_row(
        "SELECT MAX((SELECT MIN(next_at) FROM pr_watches),until_at) FROM pr_throttle WHERE id=1",
        [],
        |row| row.get(0),
    )?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    url: String,
    head_ref_oid: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    comments: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    reviews: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    mergeable: String,
    state: String,
    #[serde(deserialize_with = "checks")]
    status_check_rollup: Vec<Check>,
}

// An explicit null is valid for a PR with no checks. A missing field signals
// an incompatible response and must not clear a previously reported failure.
fn checks<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Check>, D::Error> {
    Ok(Option::<Vec<Check>>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Check {
    CheckRun {
        name: String,
        #[serde(rename = "workflowName")]
        workflow: Option<String>,
        conclusion: Option<String>,
    },
    StatusContext {
        context: String,
        state: String,
    },
}

impl Check {
    fn pending(&self) -> bool {
        match self {
            Self::CheckRun { conclusion, .. } => conclusion.as_deref().is_none_or(str::is_empty),
            Self::StatusContext { state, .. } => matches!(state.as_str(), "PENDING" | "EXPECTED"),
        }
    }

    // A rerun of a check on the same head should not send another alert.
    fn failure(&self) -> Option<(String, String)> {
        match self {
            Self::CheckRun {
                name,
                workflow,
                conclusion: Some(result),
            } if matches!(
                result.as_str(),
                "FAILURE"
                    | "TIMED_OUT"
                    | "ACTION_REQUIRED"
                    | "STARTUP_FAILURE"
                    | "CANCELLED"
                    | "STALE"
            ) =>
            {
                let workflow = workflow.as_deref().unwrap_or_default();
                let label = if workflow.is_empty() {
                    name.clone()
                } else {
                    format!("{workflow} / {name}")
                };
                Some((
                    json!(["run", workflow, name]).to_string(),
                    format!("{label} ({result})"),
                ))
            }
            Self::StatusContext { context, state }
                if matches!(state.as_str(), "ERROR" | "FAILURE") =>
            {
                Some((
                    json!(["status", context]).to_string(),
                    format!("{context} ({state})"),
                ))
            }
            _ => None,
        }
    }
}

fn parse(url: &str, bytes: &[u8]) -> Result<Pull> {
    let pr: Pull = serde_json::from_slice(bytes)
        .map_err(|_| anyhow::anyhow!("Unexpected GitHub response. Update GitHub CLI."))?;
    ensure!(
        canonical(&pr.url)? == url
            && matches!(pr.state.as_str(), "OPEN" | "MERGED" | "CLOSED")
            && pr.head_ref_oid.len() == 40
            && pr.head_ref_oid.bytes().all(|c| c.is_ascii_hexdigit()),
        "GitHub returned a different PR or invalid head. Check the PR link."
    );
    Ok(pr)
}

fn gh_install() -> Result<(PathBuf, PathBuf)> {
    // Never resolve an executable in the checkout or through relative PATH entries.
    for (key, subdir) in [
        ("ProgramW6432", "GitHub CLI"),
        ("ProgramFiles", "GitHub CLI"),
        ("LOCALAPPDATA", r"Programs\GitHub CLI"),
    ] {
        let Some(base) = env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        else {
            continue;
        };
        // A verbatim current directory can hang the Windows loader. Retain the
        // checked canonical executable, but use its verified DOS install folder.
        #[cfg(windows)]
        if !matches!(base.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        {
            continue;
        }
        let folder = base.join(subdir);
        let Ok(base) = base.canonicalize() else {
            continue;
        };
        let expected = base.join(subdir).join("gh.exe");
        if expected.is_file()
            && folder
                .join("gh.exe")
                .canonicalize()
                .is_ok_and(|p| p == expected)
        {
            return Ok((expected, folder));
        }
    }
    bail!("Install GitHub CLI in Program Files or LocalAppData/Programs and sign in with gh auth login.")
}

fn fetch(url: &str) -> Result<Pull> {
    let url = canonical(url)?;
    let (gh, folder) = gh_install()?;
    let mut cmd = Command::new(&gh);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .current_dir(folder)
        .args([
            "pr",
            "view",
            &url,
            "--json",
            "url,title,state,headRefOid,statusCheckRollup,comments,reviews,mergeable",
        ])
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not launch GitHub CLI")?;
    let stdout = child.stdout.take().context("Missing GitHub CLI output")?;
    let (send, recv) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.take(MAX_BYTES + 1).read_to_end(&mut bytes);
        let _ = send.send(read.map(|_| bytes));
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(25) => {
                thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("GitHub CLI timed out. Check your connection.");
            }
        }
    };
    let bytes = recv
        .recv_timeout(Duration::from_secs(2))
        .context("Missing GitHub CLI output")??;
    ensure!(
        bytes.len() <= MAX_BYTES as usize,
        "GitHub response exceeded 1 MiB"
    );
    ensure!(
        status.success(),
        "Cannot read PR. Check the URL, network and gh auth status."
    );
    parse(&url, &bytes)
}

pub(super) fn tick(db: &mut Connection, now: i64) -> Result<Vec<Value>> {
    tick_with(db, now, fetch)
}

fn tick_with(
    db: &mut Connection,
    now: i64,
    request: impl FnOnce(&str) -> Result<Pull>,
) -> Result<Vec<Value>> {
    // Reserve before I/O, never hold a transaction across a network call. If Zero
    // exits here the next interval can reclaim this read-only operation.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if next(&tx)?.is_none_or(|due| due > now) {
        return Ok(Vec::new());
    }
    let (id, url, project, thread, errors): (String, String, String, String, i64) = tx.query_row(
        "SELECT id,url,project,thread,errors FROM pr_watches
         WHERE next_at<=? ORDER BY next_at,rowid LIMIT 1",
        [now],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let lease = Uuid::new_v4().to_string();
    tx.execute(
        "UPDATE pr_watches SET lease=?,next_at=? WHERE id=?",
        params![lease, now + INTERVAL, id],
    )?;
    tx.execute("UPDATE pr_throttle SET until_at=? WHERE id=1", [now + GAP])?;
    tx.commit()?;

    let result = request(&url);
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let claimed = tx.execute(
        "UPDATE pr_watches SET lease=NULL WHERE id=? AND lease=?",
        params![id, lease],
    )?;
    if claimed == 0 {
        return Ok(Vec::new());
    } // Removed or superseded during the request.
    let mut events = Vec::new();
    let name = url.trim_start_matches(PREFIX).replace("/pull/", "#");
    match result {
        Err(error) => {
            let errors = errors + 1;
            let paused = errors >= MAX_ERRORS;
            let due = (!paused).then(|| now + INTERVAL * (1 << (errors - 1)));
            let state = if paused { "paused" } else { "retrying" };
            let mut detail = format!("{error} Attempt {errors} of {MAX_ERRORS}.");
            if paused {
                detail.push_str(" Add the URL again to resume.");
                events.push(super::activity(
                    &tx,
                    &project,
                    &thread,
                    "pr-paused",
                    &format!("Paused {name}"),
                    &detail,
                    now,
                )?);
            }
            tx.execute(
                "UPDATE pr_watches SET state=?,errors=?,next_at=?,detail=? WHERE id=?",
                params![state, errors, due, detail, id],
            )?;
        }
        Ok(pr) => {
            let head = &pr.head_ref_oid;
            let short = &head[..8];
            let (state, due, detail) = if pr.state == "OPEN" {
                let mut count = 0;
                let mut fresh = Vec::new();
                let mut record = tx.prepare("INSERT OR IGNORE INTO pr_alerts VALUES (?,?,?)")?;
                for (key, label) in pr.status_check_rollup.iter().filter_map(Check::failure) {
                    use sha2::{Digest, Sha256};
                    count += 1;
                    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
                    if record.execute(params![id, head, digest])? == 1 {
                        fresh.push(
                            label
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(200)
                                .collect::<String>(),
                        );
                    }
                }
                if !fresh.is_empty() {
                    let mut detail = format!(
                        "{url}\nHead {head}\n{}",
                        fresh[..fresh.len().min(20)].join("\n")
                    );
                    if fresh.len() > 20 {
                        detail.push_str(&format!("\n…and {} more", fresh.len() - 20));
                    }
                    let issue = if fresh.len() == 1 { "issue" } else { "issues" };
                    events.push(super::activity(
                        &tx,
                        &project,
                        &thread,
                        "pr-failure",
                        &format!("{name} · {short} · {} new check {issue}", fresh.len()),
                        &detail,
                        now,
                    )?);
                }
                let total = pr.status_check_rollup.len();
                let pending = pr
                    .status_check_rollup
                    .iter()
                    .filter(|c| c.pending())
                    .count();
                let checks = if total == 0 {
                    "none"
                } else if count > 0 {
                    "failing"
                } else if pending > 0 {
                    "pending"
                } else {
                    "passing"
                };
                let conflict = pr.mergeable == "CONFLICTING";
                let comments = pr.comments.len() as i64;
                let reviews = pr.reviews.len() as i64;
                let previous = tx
                    .query_row(
                        "SELECT comments,reviews,conflict,checks FROM pr_status WHERE watch=?",
                        [&id],
                        |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                r.get::<_, i64>(1)?,
                                r.get::<_, bool>(2)?,
                                r.get::<_, String>(3)?,
                            ))
                        },
                    )
                    .optional()?;
                let mut changes = Vec::new();
                if let Some((old_comments, old_reviews, old_conflict, old_checks)) = previous {
                    if comments > old_comments {
                        changes.push("New comment");
                    }
                    if reviews > old_reviews {
                        changes.push("New review");
                    }
                    if conflict && !old_conflict {
                        changes.push("Branch conflicts");
                    }
                    if checks == "passing" && old_checks != "passing" {
                        changes.push("Checks passed");
                    }
                } else if conflict {
                    changes.push("Branch conflicts");
                }
                if !changes.is_empty() {
                    events.push(super::activity(
                        &tx,
                        &project,
                        &thread,
                        "pr-change",
                        &format!("{name} · {}", changes.join(" · ")),
                        &format!("{url}\nHead {head}"),
                        now,
                    )?);
                }
                // Store counts only. Comment and review bodies never become agent input.
                tx.execute(
                    "INSERT OR REPLACE INTO pr_status VALUES(?,?,?,?,?,?)",
                    params![id, pr.title, comments, reviews, conflict, checks],
                )?;
                let detail = match checks {
                    "none" => "No checks reported".to_owned(),
                    "pending" => format!("{pending} of {total} checks pending"),
                    "failing" => format!("{count} of {total} checks need attention"),
                    _ => format!("All {total} checks passed"),
                };
                ("watching", Some(now + INTERVAL), detail)
            } else {
                let (state, kind) = if pr.state == "MERGED" {
                    ("merged", "pr-merged")
                } else {
                    ("closed", "pr-closed")
                };
                let detail = format!("PR {state}. Watching stopped.");
                events.push(super::activity(
                    &tx,
                    &project,
                    &thread,
                    kind,
                    &format!("{name} {state}"),
                    &format!("{url}\nHead {head}"),
                    now,
                )?);
                (state, None, detail)
            };
            tx.execute(
                "UPDATE pr_watches SET state=?,errors=0,head=?,next_at=?,detail=? WHERE id=?",
                params![state, head, due, detail, id],
            )?;
        }
    }
    // Dedupe and the alert itself either both survive restart or neither does.
    tx.commit()?;
    if events.is_empty() {
        events.push(json!({"kind":"pr-update","project":project,"threadId":thread,"at":now}));
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://github.com/demo/zero/pull/17";
    const START: i64 = 1_790_000_000;

    fn fixture(db: &mut Connection) -> Result<()> {
        super::super::migrate(db)?;
        add(db, "sample", "origin", URL, START)
    }

    fn snapshot(url: &str, rev: &str, state: &str) -> Result<Pull> {
        let value = json!({
            "url":URL, "state":state,"headRefOid":rev.repeat(40),
            "statusCheckRollup":[
               {"__typename":"CheckRun","workflowName":"CI","name":"test","conclusion":"FAILURE"},
               {"__typename":"CheckRun","workflowName":"CI","name":"test","conclusion":"FAILURE"},
               {"__typename":"StatusContext","context":"browser","state":"ERROR"},
               {"__typename":"CheckRun","name":"build","conclusion":null},
               {"__typename":"StatusContext","context":"lint","state":"SUCCESS"}
            ]
        });
        parse(url, &serde_json::to_vec(&value)?)
    }

    #[test]
    fn accepts_only_a_specific_github_pr() {
        assert_eq!(
            canonical(" https://github.com/DEMO/Zero/pull/17/ ").unwrap(),
            URL
        );
        for invalid in [
            "http://github.com/demo/zero/pull/17",
            "https://github.com@localhost/demo/zero/pull/17",
            "https://github.com/demo/../pull/17",
            "https://github.com/demo/a%2Fb/pull/17",
            "https://github.com/demo/zero/pull/17?x",
            "https://github.com/demo/zero/pull/0",
            "https://github.com/demo/zero/pull/17/files",
            "--help",
        ] {
            assert!(canonical(invalid).is_err(), "{invalid}");
        }
        assert!(snapshot("https://github.com/demo/zero/pull/18", "a", "OPEN").is_err());
        assert!(snapshot(URL, "z", "OPEN").is_err());
        assert!(snapshot(URL, "a", "UNKNOWN").is_err());
    }

    #[test]
    fn dedupes_per_revision_across_restart_and_stops_at_merge() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("watch.sqlite");
        let mut db = Connection::open(&path)?;
        fixture(&mut db)?;
        assert!(add(&db, "sample", "origin", URL, START).is_err());
        let alerts = tick_with(&mut db, START, |url| snapshot(url, "a", "OPEN"))?;
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["threadId"], "origin");
        assert_eq!(alerts[0]["kind"], "pr-failure");
        assert_eq!(
            db.query_row("SELECT count(*) FROM pr_alerts", [], |r| r.get::<_, i64>(0))?,
            2
        );
        drop(db);
        let mut db = Connection::open(&path)?;
        assert_eq!(
            tick_with(&mut db, START + INTERVAL, |url| snapshot(url, "a", "OPEN"))?[0]["kind"],
            "pr-update"
        );
        let pushed = tick_with(&mut db, START + 2 * INTERVAL, |url| {
            snapshot(url, "b", "OPEN")
        })?;
        assert_eq!(pushed.len(), 1);
        assert_eq!(list(&db, "sample")?[0]["head"], "b".repeat(40));
        assert_eq!(
            tick_with(&mut db, START + 3 * INTERVAL, |url| snapshot(
                url, "a", "OPEN"
            ))?[0]["kind"],
            "pr-update"
        );
        assert_eq!(
            tick_with(&mut db, START + 4 * INTERVAL, |url| snapshot(
                url, "a", "MERGED"
            ))?
            .len(),
            1
        );
        assert_eq!(next(&db)?, None);
        assert_eq!(list(&db, "sample")?[0]["state"], "merged");
        assert!(tick_with(&mut db, START + 1000, |_| panic!(
            "terminal watch was polled"
        ))?
        .is_empty());
        Ok(())
    }

    #[test]
    fn check_completion_discussion_and_conflicts_are_reported_once() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        fixture(&mut db)?;
        for i in 0..3 {
            let events = tick_with(&mut db, START + i * INTERVAL, |url| {
                let mut pr = snapshot(url, "a", "OPEN")?;
                if i > 0 {
                    pr.status_check_rollup
                        .retain(|c| !c.pending() && c.failure().is_none());
                    pr.comments.push(serde::de::IgnoredAny);
                    pr.reviews.push(serde::de::IgnoredAny);
                    pr.mergeable = "CONFLICTING".into();
                }
                Ok(pr)
            })?;
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0]["kind"],
                ["pr-failure", "pr-change", "pr-update"][i as usize]
            );
        }
        let status = list(&db, "sample")?;
        assert_eq!(status[0]["checks"], "passing");
        assert_eq!(status[0]["conflict"], true);
        Ok(())
    }

    #[test]
    fn retries_are_bounded_and_resume_is_explicit() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        fixture(&mut db)?;
        for (attempt, elapsed) in [0, 1, 3, 7].into_iter().enumerate() {
            let due = START + INTERVAL * elapsed;
            assert_eq!(next(&db)?, Some(due));
            assert!(tick_with(&mut db, due - 1, |_| panic!("polled too soon"))?.is_empty());
            let events = tick_with(&mut db, due, |_| bail!("offline"))?;
            assert_eq!(
                events[0]["kind"],
                if attempt == 3 {
                    "pr-paused"
                } else {
                    "pr-update"
                }
            );
        }
        assert_eq!(next(&db)?, None);
        assert_eq!(list(&db, "sample")?[0]["state"], "paused");
        add(&db, "sample", "origin", URL, START + 1000)?;
        assert_eq!(
            tick_with(&mut db, START + 1000, |url| snapshot(url, "c", "CLOSED"))?.len(),
            1
        );
        assert_eq!(list(&db, "sample")?[0]["state"], "closed");
        assert_eq!(next(&db)?, None);
        Ok(())
    }

    #[test]
    fn activity_write_failure_does_not_consume_an_alert() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        fixture(&mut db)?;
        db.execute_batch(
            "CREATE TEMP TRIGGER fail_activity BEFORE INSERT ON activity
             BEGIN SELECT RAISE(ABORT,'disk full'); END;",
        )?;
        assert!(tick_with(&mut db, START, |url| snapshot(url, "a", "OPEN")).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM pr_alerts", [], |r| r.get::<_, i64>(0))?,
            0
        );
        db.execute_batch("DROP TRIGGER fail_activity;")?;
        assert_eq!(next(&db)?, Some(START + INTERVAL));
        let retry = tick_with(&mut db, START + INTERVAL, |url| snapshot(url, "a", "OPEN"))?;
        assert_eq!(retry[0]["kind"], "pr-failure");
        Ok(())
    }

    #[test]
    fn removal_during_poll_cannot_notify_or_revive_and_throttle_is_global() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("watch.sqlite");
        let mut db = Connection::open(&path)?;
        fixture(&mut db)?;
        let second = Connection::open(&path)?;
        let entries = list(&db, "sample")?;
        let id = entries[0]["id"].as_str().unwrap();
        assert!(remove(&second, "wrong project", id).is_err());
        add(&db, "other", "thread", URL, START)?;
        let result = tick_with(&mut db, START, |url| {
            assert_eq!(next(&second)?, Some(START + GAP));
            remove(&second, "sample", id)?;
            snapshot(url, "a", "OPEN")
        })?;
        assert!(result.is_empty());
        assert_eq!(list(&db, "sample")?, json!([]));
        assert_eq!(
            tick_with(&mut db, START + GAP, |url| snapshot(url, "a", "OPEN"))?.len(),
            1
        );
        Ok(())
    }
}
