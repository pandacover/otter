//! A separate activity channel keeps cursor updates off the scene revision
//! and command queue. External scripts get a temporary, telemetry-only folder.
use super::*;
use serde::{Deserialize, Serialize};

const HELPER: &str = include_str!("../../../tools/blender/zero_trace.py");
const LIMIT: u64 = 512 * 1024;
type Stamp = Option<(SystemTime, u64)>;

#[derive(Default)]
pub(super) struct Feed {
    ticket: String,
    script: Option<TempDir>,
    stamps: Option<(Stamp, Stamp, String)>,
    revision: Uuid,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Batch {
    ticket: String,
    events: Vec<Event>,
}

#[derive(Deserialize, Serialize)]
struct Event {
    id: String,
    actor: String,
    phase: String,
    name: String,
    kind: String,
    detail: String,
    at: u64,
    frame: i32,
    points: Vec<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Vec<[f64; 3]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    radius: Option<f64>,
}

fn stamp(path: &Path) -> Stamp {
    let meta = fs::symlink_metadata(path).ok()?;
    (meta.is_file() && meta.len() <= LIMIT).then_some((meta.modified().ok()?, meta.len()))
}

fn read(path: &Path, ticket: &str, external: bool) -> Result<Vec<Event>> {
    let mut data = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "Oversized activity feed.");
    let mut batch: Batch = serde_json::from_slice(&data)?;
    ensure!(
        batch.ticket == ticket && batch.events.len() <= 64,
        "Invalid activity feed."
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    batch.events.retain_mut(|e| {
        if external {
            e.actor = "Script".into();
            e.phase = "external".into();
            e.id.insert_str(0, "script-");
        }
        e.at <= now + 1000
            && e.id.len() <= 64
            && e.name.len() <= 512
            && e.detail.len() <= 400
            && matches!(
                e.kind.as_str(),
                "vertex" | "edge" | "face" | "brush" | "bone" | "cursor" | "object"
            )
            && matches!(
                e.phase.as_str(),
                "applied" | "inspect" | "external" | "failed" | "working"
            )
            && (1..=64).contains(&e.points.len())
            && e.before.as_ref().is_none_or(|p| p.len() == e.points.len())
            && e.points
                .iter()
                .chain(e.before.iter().flatten())
                .flatten()
                .all(|n| n.abs() <= 1e15)
            && e.radius.is_none_or(|n| (0.0..=1e15).contains(&n))
    });
    Ok(batch.events)
}

impl Feed {
    pub(super) fn reporter(&self, ticket: &Value) -> Value {
        if ticket != &self.ticket {
            return Value::Null;
        }
        json!(self
            .script
            .as_ref()
            .map(|dir| dir.path().join("zero_trace.py")))
    }

    fn configure(&mut self, header: &Value, enabled: bool) -> Result<()> {
        if enabled && self.script.is_none() {
            let dir = tempfile::tempdir()?;
            fs::write(dir.path().join("zero_trace.py"), HELPER)?;
            let setup =
                json!({"ticket":self.ticket, "source":header["source"], "scene":header["scene"]});
            fs::write(dir.path().join("session.json"), serde_json::to_vec(&setup)?)?;
            self.script = Some(dir);
        } else if !enabled {
            self.script = None;
        }
        self.stamps = None;
        Ok(())
    }
}

impl Link {
    pub(super) fn canvas_activity(&self, thread: &str, payload: &Value) -> Result<Value> {
        ensure!(
            payload["session"] == self.id && self.admits(thread),
            "Studio access ended."
        );
        let header = self.preflight(payload)?;
        let owner = thread == self.owner;
        let mut feed = self.feed.lock().unwrap();
        if feed.ticket != header["ticket"] {
            *feed = Feed {
                ticket: header["ticket"].as_str().context("Missing ticket")?.into(),
                ..Default::default()
            };
        }
        if payload["op"] == "scriptTrace" {
            ensure!(owner, "Only the owner can connect a script.");
            feed.configure(&header, payload["enabled"] == true)?;
        }
        let local = self.path("activity.json");
        let script = feed
            .script
            .as_ref()
            .map(|dir| dir.path().join("activity.json"));
        let stamps = (
            stamp(&local),
            script.as_deref().and_then(stamp),
            self.collab.lock().unwrap().epoch().to_owned(),
        );
        ensure!(self.admits(thread), "Studio access ended.");
        if feed.stamps.as_ref() != Some(&stamps) {
            let mut events = Vec::new();
            if stamps.0.is_some() {
                events = read(&local, &feed.ticket, false).unwrap_or_default();
                let policy = self.collab.lock().unwrap();
                events.retain(|e| {
                    matches!(e.actor.as_str(), "You" | "Blender")
                        || e.actor == self.owner
                        || policy.admits(&e.actor)
                });
            }
            if let Some(path) = script.filter(|_| stamps.1.is_some()) {
                events.extend(read(&path, &feed.ticket, true).unwrap_or_default());
            }
            events.sort_by_key(|e| e.at);
            events.drain(..events.len().saturating_sub(64));
            feed.events = events;
            feed.stamps = Some(stamps);
            feed.revision = Uuid::new_v4();
        } else if payload["revision"] == json!(feed.revision) {
            return Ok(Value::Null);
        }
        let code = if let Some(dir) = feed.script.as_ref().filter(|_| owner) {
            let path = serde_json::to_string(&dir.path().join("zero_trace.py"))?;
            Some(format!(
                "import runpy\ntrace = runpy.run_path({path})['attach']()"
            ))
        } else {
            None
        };
        ensure!(self.admits(thread), "Studio access ended.");
        Ok(json!({"revision":feed.revision,"events":feed.events,"code":code}))
    }
}
