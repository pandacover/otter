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
fn host_details(item: &Value) -> Option<(String, String)> {
    let content = match item["type"].as_str()? {
        "dynamicToolCall" if item["namespace"].is_null() => &item["contentItems"],
        "mcpToolCall" if item["server"] == "zero_workspace" && item["error"].is_null() => {
            &item["result"]["content"]
        }
        _ => return None,
    };
    let tool = item["tool"].as_str()?;
    let label = match tool {
        "zero_read" => "Read workspace files",
        "zero_search" => "Search workspace files",
        "zero_edit" => "Edit workspace file",
        "zero_shell" => "PowerShell",
        "zero_blender" => "Blender Studio",
        _ => return None,
    };
    let Some(text) = content[0]["text"].as_str() else {
        return Some((label.into(), String::new()));
    };
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Some((label.into(), redact(text)));
    };
    let mut lines = Vec::new();
    match tool {
        "zero_blender" => {
            if let Some(description) = v["applied"].as_str() {
                lines.push(format!("Applied in Blender · {description}"));
            } else if let Some(description) = v["proposal"].as_str() {
                lines.push(format!("Proposed for review · {description}"));
            } else if let Some(angle) = v["angle"].as_str() {
                let frame = v["frame"].as_i64().unwrap_or_default();
                if angle == "camera" {
                    lines.push(format!("Camera render · frame {frame}"));
                } else {
                    lines.push(format!("Geometry preview · {angle} · frame {frame}"));
                }
            } else if let Some(bones) = v["bones"].as_array() {
                let name = v["name"].as_str().unwrap_or("Object");
                lines.push(format!(
                    "Inspected {name:?} · {} bones returned",
                    bones.len()
                ));
            } else if let (Some(file), Some(count)) =
                (v["file"].as_str(), v["objectCount"].as_u64())
            {
                lines.push(format!("{file} · {count} objects"));
                if let Some(active) = v["active"].as_str().filter(|name| !name.is_empty()) {
                    lines.push(format!("Active object · {active}"));
                }
            } else {
                // Avoid falling through to raw diagnostic data or revision tokens.
                lines.push("Inspected Blender scene".into());
            }
        }
        "zero_shell" => {
            lines.push(format!("Exit {}", v["exitCode"].as_i64()?));
            lines.push(v["output"].as_str()?.into());
            if v["truncated"] == true {
                lines.push("Output truncated".into());
            }
        }
        "zero_edit" if v["verified"] == true => {
            lines.push(format!("Saved and verified {}", v["path"].as_str()?));
        }
        "zero_read" | "zero_search" => {
            for file in v.as_array()? {
                lines.push(file["path"].as_str()?.into());
                if tool == "zero_read" {
                    lines.push(file["text"].as_str()?.into());
                } else {
                    let matches = file["matches"].as_array()?;
                    for hit in matches {
                        lines.push(format!(
                            "{}  {}",
                            hit["line"].as_u64()?,
                            hit["text"].as_str()?
                        ));
                    }
                    let count = file["count"].as_u64()?;
                    if count == 0 {
                        lines.push("No matches".into());
                    } else if count > matches.len() as u64 {
                        lines.push(format!("Showing {} of {count} matches", matches.len()));
                    }
                }
            }
        }
        _ => return None,
    }
    Some((label.into(), redact(&lines.join("\n"))))
}

pub(super) fn details(item: &Value) -> (String, String) {
    if let Some(details) = host_details(item) {
        return details;
    }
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
    fn native_results_are_readable_and_redacted_without_arguments() {
        let result = json!([{"path":"src/test","text":"ready\ntoken=secret\nlast line"}]);
        let item = json!({"type":"dynamicToolCall","tool":"zero_read","arguments":{"private":"never save"},"contentItems":[{"type":"inputText","text":result.to_string()}]});
        let (label, output) = details(&item);
        let resumed = json!({"type":"mcpToolCall","server":"zero_workspace","tool":"zero_read",
            "arguments":item["arguments"],"result":{"content":[{"type":"text","text":result.to_string()}]}});
        assert_eq!(details(&item), details(&resumed));
        assert_eq!(label, "Read workspace files");
        assert_eq!(
            output,
            "src/test\nready\n[Sensitive line omitted]\nlast line"
        );
    }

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
