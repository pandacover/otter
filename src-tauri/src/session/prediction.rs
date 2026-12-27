use super::*;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

// Sampling is optional. Only completions seen by this process may spend a
// request. Visiting old threads, changing focus and duplicate IPC cannot retry.
#[derive(Default)]
pub(super) struct Suggestions(Mutex<VecDeque<Entry>>);
struct Entry {
    thread: String,
    run: String,
    finished: Instant,
    cancel: Option<oneshot::Sender<()>>,
}

impl Suggestions {
    pub(super) fn ready(&self, thread: &str, run: &str) {
        let mut entries = self.0.lock().unwrap();
        entries.retain(|e| e.thread != thread);
        entries.push_front(Entry {
            thread: thread.into(),
            run: run.into(),
            finished: Instant::now(),
            cancel: None,
        });
        entries.truncate(32);
    }

    fn claim(&self, thread: &str, run: &str) -> Option<oneshot::Receiver<()>> {
        let mut entries = self.0.lock().unwrap();
        let e = entries
            .iter_mut()
            .find(|e| e.thread == thread && e.run == run)?;
        if e.finished.elapsed() > Duration::from_secs(300) || e.cancel.is_some() {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        e.cancel = Some(tx);
        Some(rx)
    }

    pub(super) fn cancel(&self, thread: &str, run: &str) {
        // Dropping the sender also handles cancellation before the RPC starts.
        self.0
            .lock()
            .unwrap()
            .retain(|e| e.thread != thread || e.run != run);
    }
}

fn suggestion(response: &Value, turn: &str) -> Option<String> {
    if response["sourceTurnId"] != turn {
        return None;
    }
    let s = response["text"].as_str()?.trim();
    if s.contains(['\n', '\r']) || s.chars().any(char::is_control) || s.chars().count() > 150 {
        return None;
    }
    let s = s.trim_matches('"').trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.starts_with(['<', '\x60', '[', '{', '/'])
    {
        return None;
    }
    Some(s.to_owned())
}

impl Engine {
    pub(super) async fn suggest(&self, t: &str, run: &str) -> R<Value> {
        let Some(cancel) = self.suggestions.claim(t, run) else {
            return Ok(Value::Null);
        };
        let result = self.sample_next(t, run, cancel).await;
        self.suggestions.cancel(t, run);
        Ok(json!(result))
    }

    async fn sample_next(
        &self,
        t: &str,
        run: &str,
        cancel: oneshot::Receiver<()>,
    ) -> Option<String> {
        let g = self.generation.load(Ordering::Acquire);
        let thread = self.thread(t).await.ok()?;
        if g == 0
            || thread["status"] != "completed"
            || thread["runId"] != run
            || thread["archived"] == true
            || thread["goal"]["status"] == "active"
            || thread["draft"].as_str().is_some_and(|s| !s.is_empty())
            || thread["attachments"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            return None;
        }
        let native = thread["nativeId"].as_str()?;
        let turn = thread["turnId"].as_str()?;
        let params = json!({
            "threadId":native, "expectedTurnId":turn, "turnTrigger":"automation",
            "effort":"low", "disableMcp":true, "interruptOnCancel":true,
            "prompt":concat!(
                "What short follow-up would the user most likely type next? Match their language and style. ",
                "Return only their single plain-text message, at most 16 words. Do not invoke tools. ",
                "Never suggest granting permission, deleting, sending, publishing, or spending. ",
                "If the task is done without an obvious next step, return NONE.")
        });
        let result = self.client.sample(g, params, cancel).await?;
        suggestion(&result, turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_fresh_run_is_claimed_once_and_superseded_work_is_cancelled() {
        let s = Suggestions::default();
        assert!(s.claim("a", "1").is_none());
        s.ready("a", "1");
        assert!(s.claim("b", "1").is_none());
        let mut previous = s.claim("a", "1").unwrap();
        assert!(s.claim("a", "1").is_none());
        s.ready("a", "2");
        assert_eq!(
            previous.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
        s.cancel("a", "1");
        assert!(s.claim("a", "2").is_some());
    }

    #[test]
    fn only_simple_text_for_the_expected_turn_can_be_previewed() {
        let r = json!({"sourceTurnId":"turn","text":"  \"Run the tests\"  "});
        assert_eq!(suggestion(&r, "turn").as_deref(), Some("Run the tests"));
        assert!(suggestion(&r, "old").is_none());
        for text in ["NONE", "  ", "line\nline", "/run", "<message>", "[tool]"] {
            assert!(suggestion(&json!({"sourceTurnId":"turn","text":text}), "turn").is_none());
        }
    }
}
