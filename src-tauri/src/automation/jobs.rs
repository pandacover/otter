use super::*;
use actions::Step;
use std::{
    collections::HashMap,
    sync::{mpsc, Arc, LazyLock, Mutex, MutexGuard},
    time::Instant,
};

const TOTAL: Duration = Duration::from_secs(1200);
const STEP: Duration = Duration::from_secs(300);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    steps: Vec<Step>,
    stop_on_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fixed: Option<FixedTime>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct FixedTime {
    time_of_day: String,
    #[serde(default)]
    weekdays: Vec<u32>,
}

impl FixedTime {
    fn after(&self, time: i64) -> Result<i64> {
        use chrono::{Datelike, Local, NaiveTime, TimeZone};
        let clock =
            NaiveTime::parse_from_str(&self.time_of_day, "%H:%M").context("Choose a local time")?;
        ensure!(self.weekdays.iter().all(|day| *day < 7), "Invalid weekday");
        let today = Local
            .timestamp_opt(time, 0)
            .single()
            .context("Invalid date")?
            .date_naive();
        for offset in 0..=14 {
            let date = today + chrono::Days::new(offset);
            if !self.weekdays.is_empty()
                && !self
                    .weekdays
                    .contains(&date.weekday().num_days_from_sunday())
            {
                continue;
            }
            // Skip nonexistent local times and use the first occurrence on a fold.
            if let Some(next) = Local.from_local_datetime(&date.and_time(clock)).earliest() {
                if next.timestamp() > time {
                    return Ok(next.timestamp());
                }
            }
        }
        bail!("No upcoming local time")
    }
}

pub(super) fn pause_changed(db: &Connection, project: &str, key: &str) -> Result<()> {
    db.execute(
        "UPDATE jobs SET next=NULL WHERE project=? AND next IS NOT NULL AND EXISTS (
            SELECT 1 FROM json_each(jobs.plan,'$.steps') WHERE json_extract(value,'$.key')=?
        )",
        params![project, key],
    )?;
    Ok(())
}

pub(super) fn set_enabled(db: &Connection, project: &str, p: &Value, time: i64) -> Result<String> {
    let key = field(p, "id")?;
    let enabled = p["enabled"].as_bool().context("Missing enabled")?;
    let (body, period, active): (String, i64, bool) = db.query_row(
        "SELECT plan,interval,next IS NOT NULL FROM jobs WHERE project=? AND id=? AND interval IS NOT NULL",
        params![project, key],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    ensure!(active != enabled, "Schedule already updated");
    let next = if enabled {
        ensure!(period > 0, "Choose a new time to reschedule");
        let plan = serde_json::from_str::<Plan>(&body)?;
        validate(db, project, &plan)?;
        Some(match &plan.fixed {
            Some(clock) => clock.after(time)?,
            None => time + period,
        })
    } else {
        None
    };
    db.execute(
        "UPDATE jobs SET next=? WHERE id=? AND project=?",
        params![next, key, project],
    )?;
    Ok(if enabled {
        "Resumed schedule"
    } else {
        "Paused schedule"
    }
    .into())
}
pub(super) struct Job {
    project: String,
    thread: String,
    name: String,
    key: Option<String>,
    plan: Plan,
}
struct Control {
    thread: String,
    cancel: Arc<AtomicBool>,
    decision: mpsc::Sender<()>,
}
static LIVE: LazyLock<Mutex<HashMap<String, Control>>> = LazyLock::new(Mutex::default);
static EXIT: AtomicBool = AtomicBool::new(false);
fn live() -> MutexGuard<'static, HashMap<String, Control>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) fn active() -> bool {
    !live().is_empty()
}
pub(super) fn shutdown() {
    EXIT.store(true, Ordering::SeqCst);
    for control in live().values() {
        stop(control)
    }
}
fn stop(control: &Control) {
    control.cancel.store(true, Ordering::SeqCst);
    let _ = control.decision.send(());
}
pub(super) fn cancel(id: &str, thread: &str) -> Result<()> {
    let registry = live();
    if let Some(c) = registry.get(id) {
        ensure!(
            c.thread == thread,
            "Open the originating thread to stop this workflow"
        );
        stop(c);
    }
    Ok(())
}
pub(super) fn approve(
    db: &mut Connection,
    project: &str,
    thread: &str,
    id: &str,
    step: usize,
) -> Result<()> {
    let registry = live();
    let c = registry.get(id).context("This request expired")?;
    ensure!(
        c.thread == thread && !c.cancel.load(Ordering::SeqCst),
        "This request is no longer available"
    );
    let tx = db.transaction()?;
    ensure!(tx.execute("UPDATE runs SET state='approved' WHERE project=? AND thread=? AND id=? AND current_step=? AND state='waiting'",
        params![project,thread,id,step as i64])?==1,"Approval expired or already answered");
    activity(
        &tx,
        project,
        thread,
        "approved",
        &format!("Approved step {step}"),
        id,
        now(),
    )?;
    tx.commit()?;
    c.decision.send(()).context("Decision expired")
}

pub(super) fn recover(db: &Connection) -> Result<()> {
    let mut stmt =
        db.prepare("SELECT project,thread,name,current_step,state,preview,job,id FROM runs")?;
    let mut runs = stmt.query([])?;
    while let Some(row) = runs.next()? {
        let project: String = row.get(0)?;
        let thread: String = row.get(1)?;
        let name: String = row.get(2)?;
        let step: i64 = row.get(3)?;
        let state: String = row.get(4)?;
        let preview: String = row.get(5)?;
        let run: String = row.get(7)?;
        activity(db,&project,&thread,"needs review",&format!("{name} interrupted"),
            &format!("Run {run} · step {step} · {state}\n{preview}\nCheck the working tree and external effects before running again. No step was replayed."),now())?;
    }
    drop(runs);
    db.execute(
        "UPDATE jobs SET next=NULL WHERE id IN(SELECT job FROM runs)",
        [],
    )?;
    db.execute("DELETE FROM runs", [])?;
    Ok(())
}

fn validate(db: &Connection, project: &str, plan: &Plan) -> Result<()> {
    ensure!((1..=8).contains(&plan.steps.len()), "Choose 1–8 steps");
    for step in &plan.steps {
        actions::checked(db, project, step)?;
    }
    Ok(())
}
pub(super) fn save(
    db: &Connection,
    project: &str,
    thread: &str,
    p: &Value,
    time: i64,
) -> Result<String> {
    let name = field(p, "name")?;
    label(name)?;
    let plan: Plan = serde_json::from_value(p["plan"].clone())?;
    validate(db, project, &plan)?;
    let interval: Option<i64> = serde_json::from_value(p["interval"].clone())?;
    let next = if let Some(seconds) = interval {
        ensure!(
            seconds == 0 || (60..=31_536_000).contains(&seconds),
            "Use an interval from 1 minute to 1 year"
        );
        ensure!(
            p["allowSchedule"].as_bool() == Some(true),
            "Confirm scheduled commands"
        );
        if let Some(clock) = &plan.fixed {
            ensure!(seconds == 86400, "Invalid fixed-time schedule");
            Some(clock.after(time)?)
        } else {
            let first = p["next"].as_i64().unwrap_or(time + seconds);
            ensure!(
                (time + 1..=time + 31_536_000).contains(&first),
                "First run must be within the next year"
            );
            Some(first)
        }
    } else {
        ensure!(plan.fixed.is_none(), "Choose a schedule");
        None
    };
    if let Some(key) = p["id"].as_str() {
        // Replace atomically in the caller's transaction. A stale due claim
        // or a stale Run button must never run the newly edited plan.
        ensure!(db.execute(
            "DELETE FROM jobs WHERE id=? AND project=? AND NOT EXISTS (SELECT 1 FROM runs WHERE job=?)",
            params![key, project, key],
        )? == 1, "Workflow changed or still running");
    }
    db.execute(
        "INSERT INTO jobs(id,project,thread,name,plan,interval,next) VALUES(?,?,?,?,?,?,?)",
        params![
            id(),
            project,
            thread,
            name,
            serde_json::to_string(&plan)?,
            interval,
            next
        ],
    )
    .context("Choose an unused workflow name")?;
    Ok(format!("Saved {name}"))
}

pub(super) fn manual(db: &Connection, project: &str, thread: &str, p: &Value) -> Result<Job> {
    let key = p["job"].as_str().map(String::from);
    let (name, plan) = if let Some(k) = &key {
        let (name, body): (String, String) = db.query_row(
            "SELECT name,plan FROM jobs WHERE id=? AND project=?",
            params![k, project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        (name, serde_json::from_str(&body)?)
    } else {
        let mut step: Step = serde_json::from_value(p["step"].clone())?;
        step.gate = false;
        (
            step.name.clone(),
            Plan {
                steps: vec![step],
                stop_on_error: true,
                fixed: None,
            },
        )
    };
    validate(db, project, &plan)?;
    Ok(Job {
        project: project.into(),
        thread: thread.into(),
        name,
        key,
        plan,
    })
}

pub(super) fn skip_offline(db: &Connection, time: i64) -> Result<()> {
    let mut stmt =
        db.prepare("SELECT id,project,thread,name,next,interval,plan FROM jobs WHERE next<=?")?;
    let entries = stmt
        .query_map([time], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (key, project, thread, name, due, period, body) in entries {
        let plan: Plan = serde_json::from_str(&body)?;
        let next = following(&plan, due, period, time)?;
        activity(
            db,
            &project,
            &thread,
            "skipped",
            &name,
            "The app was closed at the scheduled time",
            time,
        )?;
        db.execute("UPDATE jobs SET next=? WHERE id=?", params![next, key])?;
    }
    Ok(())
}

fn following(plan: &Plan, due: i64, period: i64, time: i64) -> Result<Option<i64>> {
    if let Some(clock) = &plan.fixed {
        return Ok(Some(clock.after(time)?));
    }
    Ok((period > 0).then(|| advance(due, period, time).0))
}

pub(super) fn next(db: &Connection) -> Result<Option<i64>> {
    Ok(db.query_row("SELECT min(next) FROM jobs", [], |r| r.get(0))?)
}

// UTC elapsed intervals advance from the original anchor. Clock rollback never
// reopens an occurrence. Sleep and forward jumps discard missed occurrences.
fn advance(due: i64, period: i64, time: i64) -> (i64, bool) {
    let elapsed = time - due;
    (due + (elapsed / period + 1) * period, elapsed > 45)
}

pub(super) fn tick(app: &AppHandle, db: &mut Connection, dir: &Path, time: i64) -> Result<()> {
    let due=db.query_row("SELECT id,project,thread,name,plan,next,interval FROM jobs WHERE next<=? ORDER BY next LIMIT 1",
        [time],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,i64>(5)?,r.get::<_,i64>(6)?))).optional()?;
    if let Some((key, project, thread, name, body, due, period)) = due {
        let job = Job {
            project,
            thread,
            name,
            key: Some(key),
            plan: serde_json::from_str(&body)?,
        };
        start(app, db, dir, job, Some((due, period, time)))?;
    }
    Ok(())
}

fn reserve(
    db: &Connection,
    job: &Job,
    run: &str,
    scheduled: Option<(i64, i64, i64)>,
    blocked: Option<&str>,
) -> Result<Option<Value>> {
    let time = scheduled.map_or_else(now, |(_, _, t)| t);
    if let Some((due, period, _)) = scheduled {
        let next = following(&job.plan, due, period, time)?;
        let missed = time - due > 45;
        if db.execute(
            "UPDATE jobs SET next=? WHERE id=? AND next=?",
            params![next, job.key, due],
        )? == 0
        {
            return Ok(None);
        }
        if missed || blocked.is_some() {
            let reason = if missed {
                "Missed the 45 second start window"
            } else {
                blocked.unwrap_or_default()
            };
            return Ok(Some(activity(
                db,
                &job.project,
                &job.thread,
                "skipped",
                &job.name,
                reason,
                time,
            )?));
        }
    } else if let Some(reason) = blocked {
        bail!("{reason}")
    }
    let inserted = db.execute(
        "INSERT OR IGNORE INTO runs VALUES(?,?,?,?,?,0,'starting','',?)",
        params![run, job.project, job.thread, job.name, job.key, time],
    )?;
    if inserted == 0 {
        ensure!(scheduled.is_some(), "Another workflow owns this checkout");
        return Ok(Some(activity(
            db,
            &job.project,
            &job.thread,
            "skipped",
            &job.name,
            "Another workflow owns this checkout",
            time,
        )?));
    }
    Ok(Some(activity(
        db,
        &job.project,
        &job.thread,
        "started",
        &job.name,
        run,
        time,
    )?))
}

pub(super) fn start(
    app: &AppHandle,
    db: &mut Connection,
    dir: &Path,
    job: Job,
    scheduled: Option<(i64, i64, i64)>,
) -> Result<String> {
    let lease = crate::lease::acquire(Path::new(&job.project));
    let run = id();
    let mut registry = live();
    ensure!(!EXIT.load(Ordering::SeqCst), "The app is shutting down");
    let blocked = if registry.len() >= 2 {
        Some("Two automation runs are active")
    } else {
        lease.as_ref().err().map(String::as_str)
    };
    let tx = db.transaction()?;
    let event = reserve(&tx, &job, &run, scheduled, blocked)?;
    tx.commit()?;
    let Some(event) = event else {
        return Ok(String::new());
    };
    emit(app, event.clone());
    if event["kind"] == "skipped" {
        return Ok(String::new());
    }
    let lease = lease.map_err(|message| anyhow!(message))?;
    let (send, recv) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    registry.insert(
        run.clone(),
        Control {
            thread: job.thread.clone(),
            cancel: cancel.clone(),
            decision: send,
        },
    );
    drop(registry);
    let (app, dir, token) = (app.clone(), dir.to_owned(), run.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        let result = connect(&dir).and_then(|mut db| {
            let worker = Worker {
                job: &job,
                run: &token,
                cancel: &cancel,
                recv,
                publish: &|event| emit(&app, event),
            };
            worker.execute(&mut db)
        });
        if result.is_err() {
            failure(&app)
        }
        live().remove(&token);
        wake();
    });
    Ok(run)
}

struct Worker<'a> {
    job: &'a Job,
    run: &'a str,
    cancel: &'a AtomicBool,
    recv: mpsc::Receiver<()>,
    publish: &'a dyn Fn(Value),
}
impl Worker<'_> {
    fn record(
        &self,
        db: &mut Connection,
        step: usize,
        kind: &str,
        title: &str,
        detail: &str,
        finish: bool,
    ) -> Result<()> {
        let tx = db.transaction()?;
        let job = self.job;
        let body = format!("Run {}\n{detail}", self.run);
        if finish {
            if matches!(kind, "needs review" | "blocked") {
                tx.execute("UPDATE jobs SET next=NULL WHERE id=?", [&job.key])?;
            }
            tx.execute("DELETE FROM runs WHERE id=?", [self.run])?;
        } else {
            ensure!(
                tx.execute(
                    "UPDATE runs SET current_step=?, state=?,preview=? WHERE id=?",
                    params![step as i64, kind, detail, self.run]
                )? == 1,
                "Run expired"
            );
        }
        let event = activity(&tx, &job.project, &job.thread, kind, title, &body, now())?;
        tx.commit()?;
        if matches!(kind, "waiting" | "running") || finish {
            (self.publish)(event)
        }
        Ok(())
    }
    fn execute(&self, db: &mut Connection) -> Result<()> {
        let started = Instant::now();
        let job = self.job;
        let mut status = "completed";
        let mut reason = String::new();
        let mut count = 0;
        for (i, step) in job.plan.steps.iter().enumerate() {
            let n = i + 1;
            let title = format!(
                "{} · {n}/{} · {}",
                job.name,
                job.plan.steps.len(),
                step.name
            );
            if self.cancel.load(Ordering::SeqCst) {
                status = "stopped";
                break;
            }
            if let Err(e) = actions::checked(db, &job.project, step) {
                status = "blocked";
                reason = format!("{title}\n{e:#}");
                break;
            }
            let preview = format!("{}\nPowerShell\n{}", job.project, step.command);
            if step.gate {
                self.record(db, n, "waiting", &title, &preview, false)?;
                if self
                    .recv
                    .recv_timeout(TOTAL.saturating_sub(started.elapsed()))
                    .is_err()
                {
                    status = "timeout";
                    break;
                }
                if self.cancel.load(Ordering::SeqCst) {
                    status = "stopped";
                    break;
                }
                if let Err(e) = actions::checked(db, &job.project, step) {
                    status = "blocked";
                    reason = format!("{title}\n{e:#}");
                    break;
                }
            }
            self.record(db, n, "running", &title, &preview, false)?;
            let budget = STEP.min(TOTAL.saturating_sub(started.elapsed()));
            if budget.is_zero() {
                status = "timeout";
                break;
            }
            if self.cancel.load(Ordering::SeqCst) {
                status = "stopped";
                break;
            }
            let outcome =
                process::script(&step.command, Path::new(&job.project), budget, self.cancel)
                    .unwrap_or_else(|e| process::Outcome {
                        status: "failed",
                        detail: format!("Could not launch. {e:#}"),
                    });
            self.record(
                db,
                n,
                outcome.status,
                &title,
                &format!("{preview}\n{}", outcome.detail),
                false,
            )?;
            count = n;
            if outcome.status != "completed" {
                if outcome.status == "failed" && !job.plan.stop_on_error {
                    status = "partial";
                    continue;
                }
                status = outcome.status;
                break;
            }
        }
        let skipped = job
            .plan
            .steps
            .iter()
            .skip(count)
            .map(|s| format!("\nSkipped {}", s.name))
            .collect::<String>();
        self.record(
            db,
            count,
            status,
            &job.name,
            &format!(
                "{count} of {} steps returned results.\n{reason}{skipped}",
                job.plan.steps.len()
            ),
            true,
        )
    }
}
#[cfg(test)]
mod scheduler_tests {
    use super::*;
    #[test]
    fn failed_windows_step_stops_or_continues_as_configured() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = actions::root(dir.path().to_str().unwrap())?;
        let mut db = connect(dir.path())?;
        migrate(&mut db)?;
        for (name, command) in [("A", "exit 1"), ("B", "exit 0")] {
            let def = serde_json::from_value(json!({"name": name, "command": command}))?;
            actions::save(&db, &project, None, def)?;
        }
        let catalog = actions::list(&db, &project)?;
        let steps = catalog["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| Step {
                key: a["key"].as_str().unwrap().into(),
                name: a["definition"]["name"].as_str().unwrap().into(),
                command: a["definition"]["command"].as_str().unwrap().into(),
                gate: false,
            })
            .collect();
        let mut job = Job {
            project,
            thread: "thread".into(),
            name: "Build".into(),
            key: None,
            plan: Plan {
                steps,
                stop_on_error: true,
                fixed: None,
            },
        };
        for (stop, expected, completed) in [(true, "failed", 0), (false, "partial", 1)] {
            job.plan.stop_on_error = stop;
            let run = id();
            reserve(&db, &job, &run, None, None)?;
            let (_tx, recv) = mpsc::channel();
            Worker {
                job: &job,
                run: &run,
                cancel: &AtomicBool::new(false),
                recv,
                publish: &|_| {},
            }
            .execute(&mut db)?;
            let s = snapshot(&db, &job.project)?;
            assert_eq!(s["history"][0]["kind"], expected);
            assert_eq!(
                s["history"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e["kind"] == "completed")
                    .count(),
                completed
            );
            assert!(s["runs"].as_array().unwrap().is_empty());
        }
        Ok(())
    }
    fn fixture() -> Result<(Connection, Job)> {
        let mut db = Connection::open_in_memory()?;
        migrate(&mut db)?;
        db.execute("INSERT INTO jobs(id,project,thread,name,plan,interval,next) VALUES('schedule','p','t','Build','{\"steps\":[],\"stopOnError\":true}',300,900)",[])?;
        Ok((
            db,
            Job {
                project: "p".into(),
                thread: "t".into(),
                name: "Build".into(),
                key: Some("schedule".into()),
                plan: Plan {
                    steps: vec![],
                    stop_on_error: true,
                    fixed: None,
                },
            },
        ))
    }
    #[test]
    fn once_and_local_weekday_schedules() -> Result<()> {
        use chrono::{Datelike, Local, TimeZone, Timelike};
        let (db, mut job) = fixture()?;
        assert_eq!(following(&job.plan, 900, 0, 900)?, None);
        db.execute("UPDATE jobs SET interval=0", [])?;
        skip_offline(&db, 901)?;
        assert_eq!(next(&db)?, None);

        let anchor = 1_800_000_000;
        job.plan.fixed = Some(FixedTime {
            time_of_day: "09:30".into(),
            weekdays: vec![1, 3],
        });
        let next_at = following(&job.plan, anchor, 86400, anchor)?.unwrap();
        assert!(next_at > anchor);
        let local = Local.timestamp_opt(next_at, 0).unwrap();
        assert_eq!((local.hour(), local.minute()), (9, 30));
        assert!(matches!(local.weekday().num_days_from_sunday(), 1 | 3));
        assert!(following(&job.plan, next_at, 86400, next_at)?.unwrap() > next_at);
        Ok(())
    }

    #[test]
    fn sleep_dst_and_clock_rollback_do_not_replay() -> Result<()> {
        let (db, job) = fixture()?;
        assert_eq!(
            reserve(&db, &job, "a", Some((900, 300, 900)), None)?.unwrap()["kind"],
            "started"
        );
        assert_eq!(next(&db)?, Some(1200));
        assert!(reserve(&db, &job, "b", Some((900, 300, 900)), None)?.is_none());
        assert_eq!(
            reserve(&db, &job, "c", Some((1200, 300, 1200)), None)?.unwrap()["kind"],
            "skipped"
        );
        assert_eq!(
            reserve(&db, &job, "d", Some((1500, 300, 3600)), None)?.unwrap()["kind"],
            "skipped"
        );
        assert_eq!(next(&db)?, Some(3900));
        let previous: i64 =
            db.query_row("SELECT count(*) FROM jobs WHERE next<=?", [1750], |r| {
                r.get(0)
            })?;
        assert_eq!(previous, 0);
        skip_offline(&db, 3901)?;
        assert_eq!(next(&db)?, Some(4200));
        // Pacific spring-forward and fall-back both advance by exactly 24h UTC.
        for anchor in [1_772_960_400, 1_793_516_400] {
            assert_eq!(advance(anchor, 86400, anchor + 15), (anchor + 86400, false));
            assert_eq!(
                advance(anchor, 86400, anchor + 86401),
                (anchor + 172800, true)
            );
        }
        Ok(())
    }
    #[test]
    fn simultaneous_triggers_claim_only_one_occurrence() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = connect(dir.path())?;
        migrate(&mut db)?;
        db.execute("INSERT INTO jobs(id,project,thread,name,plan,interval,next) VALUES('schedule','p','t','Build','{\"steps\":[],\"stopOnError\":true}',300,900)",[])?;
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for run in ["first", "second"] {
                let barrier = &barrier;
                let mut conn = connect(dir.path()).unwrap();
                let (_, job) = fixture().unwrap();
                scope.spawn(move || {
                    barrier.wait();
                    let tx = conn.transaction().unwrap();
                    reserve(&tx, &job, run, Some((900, 300, 900)), None).unwrap();
                    tx.commit().unwrap();
                });
            }
        });
        assert_eq!(next(&db)?, Some(1200));
        let view = snapshot(&db, "p")?;
        assert_eq!(view["runs"].as_array().unwrap().len(), 1);
        assert_eq!(view["history"].as_array().unwrap().len(), 1);
        Ok(())
    }
    #[test]
    fn crash_between_steps_disarms_schedule_and_keeps_evidence() -> Result<()> {
        let (mut db, job) = fixture()?;
        reserve(&db, &job, "run", Some((900, 300, 900)), None)?;
        db.execute(
            "UPDATE runs SET state='running',current_step=2,preview='changed files'",
            [],
        )?;
        migrate(&mut db)?;
        migrate(&mut db)?;
        assert!(next(&db)?.is_none());
        let s = snapshot(&db, "p")?;
        assert_eq!(s["history"][0]["kind"], "needs review");
        assert_eq!(s["history"].as_array().unwrap().len(), 2);
        assert!(s["runs"].as_array().unwrap().is_empty());
        Ok(())
    }
    #[test]
    fn approval_matches_thread_and_exact_step_only_once() -> Result<()> {
        let (mut db, job) = fixture()?;
        let run = id();
        reserve(&db, &job, &run, None, None)?;
        db.execute("UPDATE runs SET state='waiting',current_step=2", [])?;
        let (decision, recv) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        live().insert(
            run.clone(),
            Control {
                thread: "t".into(),
                decision,
                cancel: cancel_flag.clone(),
            },
        );
        assert!(approve(&mut db, "p", "wrong", &run, 2).is_err());
        assert!(approve(&mut db, "p", "t", &run, 1).is_err());
        approve(&mut db, "p", "t", &run, 2)?;
        assert!(approve(&mut db, "p", "t", &run, 2).is_err());
        assert!(recv.try_recv().is_ok());
        assert!(recv.try_recv().is_err());
        assert!(cancel(&run, "wrong").is_err());
        cancel(&run, "t")?;
        assert!(cancel_flag.load(Ordering::SeqCst));
        live().remove(&run);
        Ok(())
    }
}
