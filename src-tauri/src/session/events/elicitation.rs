use super::*;

pub(super) const METHOD: &str = "mcpServer/elicitation/request";

pub(super) fn prepare(params: &mut Value) -> R<Value> {
    let _ = key(params, "serverName")?;
    let _ = key(params, "message")?;
    match params["mode"].as_str() {
        Some("url") => {
            let url = tauri::Url::parse(&key(params, "url")?).msg()?;
            if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
                return Err("Only HTTPS links without embedded credentials can be opened.".into());
            }
            Ok(json!(["accept", "decline", "cancel"]))
        }
        Some("form" | "openai/form" | "openaiForm") => {
            let schema = &params["requestedSchema"];
            let fields = schema["properties"]
                .as_object()
                .ok_or("Missing form fields.")?;
            if schema["type"] != "object" || fields.len() > 32 {
                return Err("Unsupported form. Zero supports up to 32 fields.".into());
            }
            let required = schema["required"].as_array().cloned().unwrap_or_default();
            if required
                .iter()
                .any(|k| !k.as_str().is_some_and(|id| fields.contains_key(id)))
            {
                return Err("The server did not describe all required fields.".into());
            }
            let mut questions = Vec::new();
            for (id, f) in fields {
                if id.is_empty()
                    || !matches!(
                        f["type"].as_str(),
                        Some("string" | "boolean" | "integer" | "number")
                    )
                {
                    return Err(
                        "Only text, single-choice, boolean and numeric fields are supported."
                            .into(),
                    );
                }
                let mut options = Vec::new();
                if f["type"] == "boolean" {
                    options = vec![json!({"label":"true"}), json!({"label":"false"})];
                } else if let Some(items) = f["enum"].as_array() {
                    for (i, value) in items.iter().enumerate() {
                        let label = value.as_str().ok_or("Unsupported form choice.")?;
                        options.push(json!({"label":label,"description":f["enumNames"][i]}));
                    }
                } else if let Some(items) = f["oneOf"].as_array() {
                    for item in items {
                        options
                            .push(json!({"label":key(item,"const")?,"description":item["title"]}));
                    }
                }
                let title = f["title"].as_str().unwrap_or(id);
                let optional = !required.iter().any(|v| v == id);
                let description = f["description"].as_str().unwrap_or(title);
                questions.push(json!({"id":id,"header":title,"question":description,"options":options,"optional":optional,"fieldType":f["type"]}));
            }
            params["questions"] = json!(questions);
            Ok(json!(["submit", "decline", "cancel"]))
        }
        _ => Err("Unsupported server prompt type.".into()),
    }
}

pub(super) fn answer(params: &Value, decision: &str, answers: &Value) -> R<Value> {
    if decision != "submit" {
        return Ok(json!({"action":decision,"content":null}));
    }
    let mut content = json!({});
    for q in params["questions"].as_array().ok_or("Invalid form.")? {
        let id = key(q, "id")?;
        let field = &params["requestedSchema"]["properties"][&id];
        let raw = answers[&id][0].as_str().unwrap_or_default();
        if raw.trim().is_empty() {
            if q["optional"] == true {
                continue;
            }
            return Err(format!("Complete {id}."));
        }
        if q["options"]
            .as_array()
            .is_some_and(|items| !items.is_empty() && !items.iter().any(|o| o["label"] == raw))
        {
            return Err(format!("Choose an available value for {id}."));
        }
        content[&id] = match field["type"].as_str() {
            Some("boolean") => json!(raw.parse::<bool>().msg()?),
            Some("number" | "integer") => {
                let number: Value = serde_json::from_str(raw)
                    .map_err(|_| format!("Enter a valid number for {id}."))?;
                let n = number.as_f64().ok_or("Expected a number.")?;
                if (field["type"] == "integer" && !number.is_i64() && !number.is_u64())
                    || field["minimum"].as_f64().is_some_and(|min| n < min)
                    || field["maximum"].as_f64().is_some_and(|max| n > max)
                {
                    return Err(format!("Invalid number for {id}."));
                }
                number
            }
            Some("string") => {
                let len = raw.chars().count() as u64;
                if field["minLength"].as_u64().is_some_and(|min| len < min)
                    || field["maxLength"].as_u64().is_some_and(|max| len > max)
                {
                    return Err(format!("Invalid length for {id}."));
                }
                json!(raw)
            }
            _ => return Err("Unsupported field.".into()),
        };
    }
    Ok(json!({"action":"accept","content":content}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submits_typed_fields_only() {
        let mut p = json!({"message":"Choose","serverName":"example","mode":"form","requestedSchema":{"type":"object","properties":{"count":{"type":"integer","minimum":1},"ok":{"type":"boolean"},"mode":{"type":"string","enum":["a","b"]}},"required":["count","ok"]}});
        prepare(&mut p).unwrap();
        let a = json!({"count":["2"],"ok":["false"],"untrusted":["extra"]});
        assert_eq!(
            answer(&p, "submit", &a).unwrap(),
            json!({"action":"accept","content":{"count":2,"ok":false}})
        );
        assert!(answer(&p, "submit", &json!({"count":["0"],"ok":["false"]})).is_err());
        assert!(answer(
            &p,
            "submit",
            &json!({"count":["1"],"ok":["true"],"mode":["c"]})
        )
        .is_err());
        assert_eq!(
            answer(&p, "decline", &a).unwrap(),
            json!({"action":"decline","content":null})
        );
    }
}
