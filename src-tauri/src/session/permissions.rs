use super::*;

// Keep the original workspace-write/on-request pair for migrated threads and queues.
// A supervised task may still write through explicit approvals, so it needs a writer lease.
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

const POLICIES: [Policy; 5] = [
    policy("readOnly", "read-only", "on-request", "user"),
    policy("edits", "workspace-write", "on-request", "user"),
    policy("supervised", "read-only", "on-request", "user"),
    policy("auto", "workspace-write", "on-request", "auto_review"),
    policy("full", "danger-full-access", "never", "user"),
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

pub(super) fn sandbox(thread: &Value) -> Value {
    let p = selected(thread);
    json!({"cwd":thread["cwd"], "sandbox":p.sandbox, "approvalPolicy":p.approval,
           "approvalsReviewer":p.reviewer, "model":thread["model"]})
}

pub(super) fn matches(session: &Value, thread: &Value) -> bool {
    let p = selected(thread);
    let sandbox = match p.sandbox {
        "workspace-write" => "workspaceWrite",
        "danger-full-access" => "dangerFullAccess",
        _ => "readOnly",
    };
    session["sandbox"]["type"] == sandbox
        && session["approvalPolicy"] == p.approval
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
    Ok(Some(json!({
        "mode":if plan {"plan"} else {"default"},
        "settings":{"model":model,"reasoning_effort":effort,"developer_instructions":null}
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
            "readOnly"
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
