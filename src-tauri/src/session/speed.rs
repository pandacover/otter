use super::*;

// Codex advertises wire IDs separately from localized names. Older catalogs
// used a list of speed names with a different turn parameter.
pub(super) fn normalize(model: &mut Value) {
    if !model.is_object() {
        return;
    }
    if let Some(tiers) = model["serviceTiers"].as_array_mut() {
        let mut seen = std::collections::HashSet::new();
        tiers.retain(|tier| {
            tier["id"]
                .as_str()
                .is_some_and(|id| valid(id) && id != "default" && seen.insert(id.to_owned()))
                && tier["name"].as_str().is_some_and(|v| !v.trim().is_empty())
        });
    } else if model["additionalSpeedTiers"]
        .as_array()
        .is_some_and(|values| values.iter().any(|v| v == "fast"))
    {
        model["serviceTiers"] = json!([{"id":"fast","name":"Fast","description":"Faster responses with increased usage"}]);
        model["legacySpeed"] = json!(true);
    }
}

fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

// A new model never inherits a paid tier by accident. An explicit null
// also returns to Standard, even if the thread previously used Fast.
pub(super) fn selection<'a>(request: &'a Value, previous: &'a Value) -> anyhow::Result<&'a str> {
    let value = match request.get("serviceTier") {
        Some(value) => value,
        None if request
            .get("model")
            .is_some_and(|m| m != &previous["model"]) =>
        {
            return Ok("default")
        }
        None => &previous["serviceTier"],
    };
    if value.is_null() {
        return Ok("default");
    }
    value
        .as_str()
        .filter(|v| valid(v))
        .ok_or_else(|| anyhow::anyhow!("Invalid model speed."))
}

pub(super) fn check(model: &Value, tier: &Value) -> R<()> {
    if tier.is_null()
        || tier == "default"
        || model["serviceTiers"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item["id"] == *tier))
    {
        return Ok(());
    }
    Err("This speed is unavailable for the selected model. Choose a supported speed.".into())
}

pub(super) fn apply(turn: &mut Value, tier: &Value, legacy: bool) {
    if legacy {
        turn["serviceTier"] = if tier == "default" {
            Value::Null
        } else {
            tier.clone()
        };
    } else {
        // Omission inherits the native session's speed, even after a change
        // back to Standard. Override just this turn, never a steering message.
        turn["serviceTierForTurn"] = tier.clone();
    }
}
