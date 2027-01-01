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
    if response["sourceTurnId"].is_string() && response["sourceTurnId"] != turn {
        return None;
    }
    let s = response["text"].as_str()?.trim();
    let s = s
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(s)
        .trim();
    let lower = s.to_lowercase();
    let phrase = lower.trim_end_matches(['.', '!', '…']);
    if !s.chars().any(char::is_alphanumeric)
        || s.starts_with("Delegated task")
        || lower
            .strip_prefix("update on pull request #")
            .is_some_and(|tail| {
                tail.starts_with(|c: char| c.is_ascii_digit())
                    && tail
                        .trim_start_matches(|c: char| c.is_ascii_digit())
                        .starts_with([',', ':', ' '])
            })
        || matches!(
            phrase,
            "no suggestion" | "no suggestions" | "nothing to suggest"
        )
        || (!s.contains([':', '"', '“', '‘', '`'])
            && (phrase.ends_with(", so no suggestion")
                || phrase.ends_with(", so no suggestions")
                || phrase.ends_with("; nothing to suggest")))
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
            "effort":"low",
            "prompt":"Predict the human user's next message in their own words, under 20 words. Never mimic automatic notifications. If there's no clear follow-up, reply with nothing. Output only the message. Do not use tools."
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
    fn rejects_empty_predictions_and_automatic_updates() {
        let r = json!({"sourceTurnId":"turn","text":"  \"Run the tests\"  "});
        assert_eq!(suggestion(&r, "turn").as_deref(), Some("Run the tests"));
        assert!(suggestion(&r, "old").is_none());
        for text in [
            "…",
            "No suggestion!",
            "Delegated task 4",
            "Update on pull request #9: done",
        ] {
            assert!(suggestion(&json!({"sourceTurnId":"turn","text":text}), "turn").is_none());
        }
    }
}
