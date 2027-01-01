use super::*;

struct Policy {
    id: &'static str,
    sandbox: &'static str,
    approval: &'static str,
    reviewer: &'static str,
}

const fn policy(
    id: &'static str,
    sandbox: &'static str,
    approval: &'static str,
    reviewer: &'static str,
) -> Policy {
    Policy {
        id,
        sandbox,
        approval,
        reviewer,
    }
}

const POLICIES: [Policy; 4] = [
    policy("supervised", "read-only", "untrusted", "user"),
    policy("edits", "workspace-write", "on-request", "user"),
    policy("auto", "workspace-write", "on-request", "auto_review"),
    policy("full", "danger-full-access", "granular", "user"),
];

pub(super) fn valid(id: &str) -> bool {
    POLICIES.iter().any(|p| p.id == id)
}

fn selected(thread: &Value) -> &'static Policy {
    if thread["readOnly"] == true {
        return &POLICIES[0];
    }
    match thread["permission"].as_str() {
        None | Some("workspace") => &POLICIES[1],
        Some(id) => POLICIES.iter().find(|p| p.id == id).unwrap_or(&POLICIES[0]),
    }
}

pub(super) fn mode(thread: &Value) -> &'static str {
    selected(thread).id
}

impl Policy {
    fn approval_policy(&self) -> Value {
        if self.approval == "granular" {
            // Full access still permits browsers and apps to ask the user for input.
            json!({"granular":{
                "mcp_elicitations":true,
                "request_permissions":false,
                "rules":false,
                "sandbox_approval":false,
                "skill_approval":false
            }})
        } else {
            json!(self.approval)
        }
    }

    fn sandbox_type(&self) -> &'static str {
        match self.sandbox {
            "workspace-write" => "workspaceWrite",
            "danger-full-access" => "dangerFullAccess",
            _ => "readOnly",
        }
    }
}

pub(super) fn sandbox(thread: &Value) -> Value {
    let p = selected(thread);
    json!({"cwd":thread["cwd"], "sandbox":p.sandbox, "approvalPolicy":p.approval_policy(),
           "approvalsReviewer":p.reviewer, "model":thread["model"]})
}

pub(super) fn turn(thread: &Value) -> Value {
    let p = selected(thread);
    json!({
        "cwd":thread["cwd"], "sandboxPolicy":{"type":p.sandbox_type()},
        "approvalPolicy":p.approval_policy(), "approvalsReviewer":p.reviewer, "summary":"auto"
    })
}

pub(super) fn matches(session: &Value, thread: &Value) -> bool {
    let p = selected(thread);
    session["sandbox"]["type"] == p.sandbox_type()
        && session["approvalPolicy"] == p.approval_policy()
        && (session["approvalsReviewer"] == p.reviewer
            || (p.reviewer == "auto_review" && session["approvalsReviewer"] == "guardian_subagent"))
}

pub(super) fn restrictions(requirements: &Value) -> Value {
    let mut blocked = json!({});
    for p in POLICIES {
        if requirements["allowLocal"] == false {
            blocked[p.id] = json!("Local sessions are disabled by policy.");
            continue;
        }
        for (field, expected) in [
            ("allowedSandboxModes", p.sandbox),
            ("allowedApprovalPolicies", p.approval),
            ("allowedApprovalsReviewers", p.reviewer),
        ] {
            if requirements[field]
                .as_array()
                .is_some_and(|a| !a.iter().any(|v| v == expected))
            {
                blocked[p.id] = json!(format!("Managed policy disallows {expected}."));
                break;
            }
        }
    }
    blocked
}

pub(super) fn check(thread: &Value, identity: &Value) -> R<()> {
    if let Some(reason) = identity["permissionBlocks"][mode(thread)].as_str() {
        return Err(format!("{reason} Choose another permission mode."));
    }
    Ok(())
}

pub(super) fn collaboration(
    plan: bool,
    identity: &Value,
    model: &Value,
    effort: &Value,
) -> R<Option<Value>> {
    if identity["planAvailable"] != true {
        return if plan {
            Err("Plan mode is unavailable. Refresh Codex or switch to Build.".into())
        } else {
            Ok(None)
        };
    }
    let model = model
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or("Choose a model.")?;
    let mut settings = json!({"model":model});
    if effort.is_string() {
        settings["reasoning_effort"] = effort.clone();
    }
    Ok(Some(json!({
        "mode":if plan {"plan"} else {"default"}, "settings":settings
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_modes_require_matching_negotiation() {
        for p in POLICIES {
            let thread = json!({"permission":p.id});
            let request = sandbox(&thread);
            let actual = json!({"sandbox":{"type":match p.sandbox {
                "read-only" => "readOnly", "workspace-write" => "workspaceWrite", _ => "dangerFullAccess"
            }}, "approvalPolicy": request["approvalPolicy"], "approvalsReviewer":request["approvalsReviewer"]});
            for other in POLICIES {
                assert_eq!(
                    matches(&actual, &json!({"permission":other.id})),
                    p.sandbox == other.sandbox && p.reviewer == other.reviewer
                );
            }
        }
        assert_eq!(
            mode(&json!({"readOnly":true,"permission":"full"})),
            "supervised"
        );
        assert_eq!(mode(&json!({"readOnly":false})), "edits");
        let blocks = restrictions(
            &json!({"allowedSandboxModes":["read-only","workspace-write"],"allowedApprovalsReviewers":["user"]}),
        );
        assert!(blocks["full"].is_string());
        assert!(blocks["auto"].is_string());
        assert!(blocks["edits"].is_null());
    }

    #[test]
    fn planning_requires_support_and_can_switch_back_to_build() {
        let model = json!("gpt");
        assert!(collaboration(true, &json!({}), &model, &Value::Null).is_err());
        for (plan, name) in [(true, "plan"), (false, "default")] {
            let params =
                collaboration(plan, &json!({"planAvailable":true}), &model, &json!("high"))
                    .unwrap()
                    .unwrap();
            assert_eq!(params["mode"], name);
            assert_eq!(params["settings"]["reasoning_effort"], "high");
        }
    }
}
