use super::*;
use regex::Regex;
use std::sync::LazyLock;

// Only persist the human-readable part of new tool evidence. Never save binary
// output, tool arguments or transport metadata. Redaction is best effort.
static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?i)-----BEGIN [A-Z ]*PRIVATE KEY-----|(?:gh[pousr]_|sk-)[a-z0-9_-]{16,}|AKIA[A-Z0-9]{16}|\bBearer\s+\S+|(?:password|passwd|api[_-]?key|secret|token|authorization|cookie)["']?\s*[:=]|\bhttps?://[^/\s]+:[^/\s]+@"#
).unwrap()
});

fn redact(text: &str) -> String {
    if text.contains("PRIVATE KEY-----") {
        return "[Private key material omitted]".into();
    }
    text.lines()
        .map(|line| {
            if SENSITIVE.is_match(line) {
                "[Sensitive line omitted]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Format only the tools' bounded results. Their original arguments may
// contain private commands or replacement text and must never enter history.
pub(super) fn details(item: &Value) -> (String, String) {
    let mut lines = Vec::new();
    let title = if item["type"] == "fileChange" {
        let changes = item["changes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for change in changes {
            let path = change["path"].as_str().unwrap_or("Unknown file");
            let action = match change["kind"]["type"].as_str() {
                Some("add") => "Add",
                Some("delete") => "Delete",
                _ => "Edit",
            };
            let target = change["kind"]["move_path"]
                .as_str()
                .map(|s| format!(" → {s}"))
                .unwrap_or_default();
            lines.push(format!("{action} {path}{target}"));
            if let Some(diff) = change["diff"].as_str() {
                lines.push(diff.to_owned());
            }
        }
        match changes.len() {
            0 => "File changes".to_owned(),
            1 => lines[0].clone(),
            n => format!("{} +{} more", lines[0], n - 1),
        }
    } else {
        let service = item["server"]
            .as_str()
            .or_else(|| item["namespace"].as_str())
            .unwrap_or("Tool");
        let tool = item["tool"].as_str().unwrap_or("call");
        if let Some(error) = item["error"]["message"]
            .as_str()
            .or_else(|| item["error"].as_str())
        {
            lines.push(format!("Error · {error}"));
        }
        let result = &item["result"];
        for part in result["content"]
            .as_array()
            .or_else(|| item["contentItems"].as_array())
            .into_iter()
            .flatten()
        {
            if let Some(text) = part["text"].as_str() {
                lines.push(text.to_owned());
            } else {
                lines.push("[Non-text result omitted]".into());
            }
        }
        if !result["structuredContent"].is_null() && lines.is_empty() {
            lines.push(result["structuredContent"].to_string());
        }
        format!("{service} · {tool}")
    };
    (
        redact(&title).chars().take(240).collect(),
        redact(&lines.join("\n")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_changes_and_bounded_text_only() {
        let file = json!({"id":"1","type":"fileChange","changes":[{"kind":{"type":"update"},"path":"main.rs","diff":"-old\n+new\n+token=secret"}]});
        let row = item_message("t", "r", &file, true).unwrap();
        assert_eq!(row["toolLabel"], "Edit main.rs");
        let mut multiple = file.clone();
        multiple["changes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":{"type":"add"},"path":"lib.rs"}));
        let batch = item_message("t", "r", &multiple, true).unwrap();
        assert_eq!(batch["toolLabel"], "Edit main.rs +1 more");
        assert_eq!(batch["fileCount"], 2);
        assert_eq!(
            row["text"],
            "Edit main.rs\n-old\n+new\n[Sensitive line omitted]"
        );
        let tool = json!({"id":"2","type":"mcpToolCall","tool":"read","server":"db","arguments":{"password":"sensitive"},"result":{"content":[{"text":"x".repeat(70000)},{"imageUrl":"hidden"},{"text":"tail\nAuthorization: Bearer sensitive"}]}});
        let row = item_message("t", "r", &tool, true).unwrap();
        assert_eq!(row["truncated"], true);
        assert!(row["text"].as_str().unwrap().contains("tail"));
        assert!(!row.to_string().contains("hidden") && !row.to_string().contains("sensitive"));
    }
}
