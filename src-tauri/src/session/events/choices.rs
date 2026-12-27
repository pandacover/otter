use super::*;

fn can_review(method: &str, p: &Value) -> bool {
    match method {
        "item/commandExecution/requestApproval" => {
            let network = &p["networkApprovalContext"];
            if !network.is_null() {
                return key(network, "host").is_ok()
                    && matches!(
                        network["protocol"].as_str(),
                        Some("http" | "https" | "socks5Tcp" | "socks5Udp")
                    );
            }
            key(p, "command").is_ok() && (p["kind"] != "writeStdin" || key(p, "itemId").is_ok())
        }
        "item/permissions/requestApproval" => p["permissions"]
            .as_object()
            .is_some_and(|m| m.values().any(|v| !v.is_null())),
        "item/fileChange/requestApproval" => {
            key(p, "itemId").is_ok()
                && (key(p, "grantRoot").is_ok() || key(p, "proposedChanges").is_ok())
        }
        _ => false,
    }
}

fn valid_rule(d: &Value) -> bool {
    if d.as_object().is_none_or(|m| m.len() != 1) {
        return false;
    }
    let network = &d["applyNetworkPolicyAmendment"]["network_policy_amendment"];
    let exec = &d["acceptWithExecpolicyAmendment"]["execpolicy_amendment"];
    (key(network, "host").is_ok() && matches!(network["action"].as_str(), Some("allow" | "deny")))
        || exec.as_array().is_some_and(|v| {
            !v.is_empty()
                && v.iter()
                    .all(|item| item.as_str().is_some_and(|t| !t.is_empty()))
        })
}

pub(super) fn decisions(
    method: &str,
    params: &mut Value,
    read_only: bool,
) -> Option<(Value, Option<String>)> {
    match method {
        "item/tool/requestUserInput" => return Some((json!(["submit", "cancel"]), None)),
        elicitation::METHOD => {
            return Some(match elicitation::prepare(params) {
                Ok(options) => (options, None),
                Err(reason) => (json!(["decline", "cancel"]), Some(reason)),
            })
        }
        "item/commandExecution/requestApproval"
        | "item/fileChange/requestApproval"
        | "item/permissions/requestApproval" => {}
        _ => return None,
    }
    let blocked = if read_only {
        Some("This task is read only. Extra access is blocked.".to_string())
    } else if !can_review(method, params) {
        Some("Codex did not provide enough information to approve this request.".to_string())
    } else {
        None
    };
    let mut options = Vec::new();
    let defaults = if method == "item/permissions/requestApproval" {
        json!(["accept", "acceptForSession", "decline"])
    } else if matches!(params["kind"].as_str(), Some("writeStdin" | "humanCommand")) {
        json!(["accept", "decline", "cancel"])
    } else {
        json!(["accept", "acceptForSession", "decline", "cancel"])
    };
    let offered = if params["availableDecisions"].is_null() {
        &defaults
    } else {
        &params["availableDecisions"]
    };
    for (index, choice) in offered.as_array().into_iter().flatten().enumerate() {
        if matches!(choice.as_str(), Some("decline" | "cancel")) {
            options.push(choice.clone());
        } else if blocked.is_none() {
            if defaults.as_array().unwrap().contains(choice) {
                options.push(choice.clone());
            } else if method == "item/commandExecution/requestApproval"
                && params["kind"] != "humanCommand"
                && params["kind"] != "writeStdin"
                && valid_rule(choice)
            {
                options.push(json!(format!("rule-{index}")));
            }
        }
    }
    Some((Value::Array(options), blocked))
}

pub(in crate::session) fn answer_value(request: &Value, p: &Value) -> R<Value> {
    let decision = key(p, "decision")?;
    if !request["decisions"]
        .as_array()
        .is_some_and(|v| v.iter().any(|d| d == &decision))
    {
        return Err("Decision unavailable.".into());
    }
    let params = &request["params"];
    match request["method"].as_str() {
        Some("item/permissions/requestApproval") => {
            let grant = match decision.as_str() {
                "accept" | "acceptForSession" => params["permissions"].clone(),
                _ => json!({}),
            };
            let scope = if decision == "acceptForSession" {
                "session"
            } else {
                "turn"
            };
            Ok(json!({"permissions":grant,"scope":scope}))
        }
        Some(elicitation::METHOD) => elicitation::answer(params, &decision, &p["answers"]),
        Some("item/tool/requestUserInput") => {
            let mut answers = json!({});
            if decision == "submit" {
                for question in params["questions"].as_array().ok_or("Missing questions.")? {
                    let id = key(question, "id")?;
                    let a = p["answers"][&id]
                        .as_array()
                        .filter(|a| !a.is_empty() && a.iter().all(Value::is_string))
                        .ok_or("Answer all questions.")?;
                    answers[id] = json!({"answers":a});
                }
            }
            Ok(json!({"answers":answers}))
        }
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => {
            if let Some(index) = decision.strip_prefix("rule-") {
                // Only the index crosses the trust boundary. Never apply a client-supplied rule.
                let rule = &params["availableDecisions"][index.parse::<usize>().msg()?];
                if !valid_rule(rule) {
                    return Err("Invalid policy change.".into());
                }
                return Ok(json!({"decision":rule}));
            }
            Ok(json!({"decision":decision}))
        }
        _ => Err("Unsupported request.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_intersected_with_policy_and_available_decisions() {
        let method = "item/commandExecution/requestApproval";
        let mut p = json!({"command":null,"networkApprovalContext":{"host":"example.org","protocol":"https"},"availableDecisions":["accept","decline"]});
        assert_eq!(
            decisions(method, &mut p, false).unwrap().0,
            json!(["accept", "decline"])
        );
        assert_eq!(
            decisions(method, &mut p, true).unwrap().0,
            json!(["decline"])
        );
        p["networkApprovalContext"] = Value::Null;
        assert_eq!(
            decisions(method, &mut p, false).unwrap().0,
            json!(["decline"])
        );
        p["command"] = json!("build");
        p["availableDecisions"] = json!(["acceptForSession","decline",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["build"]}}]);
        let (choices, _) = decisions(method, &mut p, false).unwrap();
        assert_eq!(choices, json!(["acceptForSession", "decline", "rule-2"]));
        let req = json!({"method":method,"params":p,"decisions":choices});
        assert_eq!(
            answer_value(&req, &json!({"decision":"rule-2","rule":"malicious"})).unwrap()
                ["decision"],
            p["availableDecisions"][2]
        );
        assert!(answer_value(&req, &json!({"decision":"rule-1"})).is_err());
        let req = json!({"method":"item/permissions/requestApproval","params":{"permissions":{"network":{"enabled":true}}},"decisions":["acceptForSession"]});
        assert_eq!(
            answer_value(&req, &json!({"decision":"acceptForSession"})).unwrap()["scope"],
            "session"
        );
    }
}
