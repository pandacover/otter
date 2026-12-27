//! Restricted calls run in a fresh Codex sandbox. A standalone command carries
//! no thread context, so always pass an explicit, narrowed sandbox policy.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    time::Duration,
};
use tokio::time::timeout;
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ACCESS_DENIED},
    Security::{IsTokenRestricted, TOKEN_QUERY},
    Storage::FileSystem::SYNCHRONIZE,
    System::Threading::{CreateEventW, GetCurrentProcess, OpenEventW, OpenProcessToken},
};

const INPUT: &str = "ZERO_SANDBOX_TASK";
const UNAVAILABLE: &str =
    "Restricted worker unavailable. Use a built-in Codex tool with the current permissions.";
const UNCERTAIN: &str =
    "Sandboxed command interrupted. Effects unknown. Inspect the workspace before retrying.";

// Windows derives the implicit writable directory from the server process.
// Do not add write roots to the main client, whose cwd is the home directory.
// This command-only connection is lazy and reused within one verified run.
pub(super) struct Workspace {
    client: Client,
    generation: u64,
}

impl Workspace {
    async fn open(root: &Path, dir: &Path) -> R<Self> {
        files::workspace(root).msg()?;
        let (tx, mut rx) = mpsc::channel(16);
        let client = Client::isolated(tx, dir);
        // This connection never starts a thread or accepts approvals.
        tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                if matches!(
                    event,
                    Event::Closed { .. } | Event::Message { id: Some(_), .. }
                ) {
                    break;
                }
            }
        });
        let generation = client
            .connect_workspace(root.to_owned())
            .await
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self { client, generation })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.client.shutdown();
    }
}

fn narrow(policy: &Value, name: &str) -> R<Value> {
    let write = match policy["type"].as_str() {
        Some("readOnly") => false,
        Some("workspaceWrite") => true,
        _ => return Err(UNAVAILABLE.into()),
    };
    match name {
        "zero_edit" if !write => {
            Err("Editing requires approval. Use the built-in patch tool.".into())
        }
        "zero_edit" | "zero_shell" if write => Ok(json!({
            "type":"workspaceWrite", "networkAccess":false, "writableRoots":[],
            "excludeTmpdirEnvVar":true, "excludeSlashTmp":true
        })),
        "zero_read" | "zero_search" | "zero_shell" => {
            Ok(json!({"type":"readOnly","networkAccess":false}))
        }
        _ => Err("Unknown sandbox tool.".into()),
    }
}

// Windows command/exec currently lacks streaming stdin and termination. Use
// one bounded environment value (no argument text on the command line) and
// a randomly named kernel object whose lifetime tracks the parent future.
fn marker_name(id: &str) -> Vec<u16> {
    format!("Global\\Zero-{id}\0").encode_utf16().collect()
}

fn marker(id: &str) -> R<OwnedHandle> {
    let name = marker_name(id);
    // SAFETY: name is NUL-terminated. Default security, non-inheritable handle.
    let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
    if h.is_null() {
        return Err(UNAVAILABLE.into());
    }
    // SAFETY: CreateEventW returned a handle owned by the caller.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

fn running(name: &[u16]) -> bool {
    // SAFETY: marker_name provides a terminated string. Never retain a second
    // handle between polls, so parent shutdown also cancels the worker.
    unsafe {
        let handle = OpenEventW(SYNCHRONIZE, 0, name.as_ptr());
        if handle.is_null() {
            // A different sandbox user may only observe existence. A missing
            // event gives ERROR_FILE_NOT_FOUND instead.
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        drop(OwnedHandle::from_raw_handle(handle));
        true
    }
}

fn restricted() -> bool {
    let mut token = std::ptr::null_mut();
    // SAFETY: query this process's own primary token. Never accept policy or
    // environment flags as evidence that Windows actually sandboxed us.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let _token = OwnedHandle::from_raw_handle(token);
        IsTokenRestricted(token) != 0
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Task {
    id: String,
    root: PathBuf,
    name: String,
    args: Value,
}

fn work() -> R<Value> {
    if !restricted() {
        return Err(UNAVAILABLE.into());
    }
    let encoded = std::env::var(INPUT).map_err(|_| UNAVAILABLE)?;
    // Called by the standalone helper before starting any threads.
    std::env::remove_var(INPUT);
    let task: Task = serde_json::from_slice(&STANDARD.decode(encoded).map_err(|_| UNAVAILABLE)?)
        .map_err(|_| UNAVAILABLE)?;
    let root = files::workspace(&task.root).msg()?;
    if root != files::workspace(&std::env::current_dir().msg()?).msg()? {
        return Err(UNAVAILABLE.into());
    }
    let marker = marker_name(&task.id);
    if !running(&marker) {
        return Err("Task cancelled.".into());
    }
    let (stop, cancelled) = watch::channel(false);
    std::thread::spawn(move || {
        while running(&marker) {
            std::thread::sleep(Duration::from_millis(20));
        }
        stop.send_replace(true);
    });
    if task.name == "zero_shell" {
        let mut cancelled = cancelled;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .msg()?;
        rt.block_on(async {
            tokio::select! {
                biased;
                _ = cancelled.changed() => Err(UNCERTAIN.into()),
                result = shell::restricted(&root, task.args) => result,
            }
        })
    } else {
        files::restricted(&root, &task.name, task.args, &cancelled).map_err(|e| format!("{e:#}"))
    }
}

pub(super) fn worker() -> R<()> {
    serde_json::to_writer(std::io::stdout().lock(), &work()).msg()
}

fn reply(value: Value) -> R<Value> {
    if value["exitCode"] != 0 {
        return Err(UNCERTAIN.into());
    }
    serde_json::from_str::<R<Value>>(value["stdout"].as_str().ok_or(UNCERTAIN)?)
        .map_err(|_| UNCERTAIN)?
}

pub(super) async fn execute(
    engine: &Engine,
    g: u64,
    writer: &tokio::sync::OnceCell<Workspace>,
    root: &Path,
    policy: &Value,
    name: &str,
    args: Value,
    mut cancel: watch::Receiver<bool>,
) -> R<Value> {
    let policy = narrow(policy, name)?;
    let id = uid();
    let limit = if name == "zero_shell" {
        let ms = args["timeoutMs"].as_u64().unwrap_or(30000);
        if !(100..=45000).contains(&ms) {
            return Err("Sandboxed shell timeout must be between 100 and 45000 ms.".into());
        }
        ms + 3000
    } else {
        15000
    };
    let input = serde_json::to_vec(&Task {
        id: id.clone(),
        root: root.to_owned(),
        name: name.to_owned(),
        args,
    })
    .msg()?;
    if input.len() > 23 * 1024 {
        return Err(
            "Sandbox input exceeds 23 KiB. Use a built-in tool for a larger operation.".into(),
        );
    }
    let (client, g) = if policy["type"] == "workspaceWrite" {
        let workspace = tokio::select! {
            biased;
            _ = cancel.changed() => return Err("Task cancelled.".into()),
            result = writer.get_or_try_init(|| Workspace::open(root, &engine.dir)) => result?,
        };
        (&workspace.client, workspace.generation)
    } else {
        (&engine.client, g)
    };
    let params = json!({
        "command":[std::env::current_exe().msg()?,"--zero-sandbox-worker"],
        "cwd":root, "processId":id, "sandboxPolicy":policy,
        // Windows rejects outputBytesCap. The file and shell engines already
        // bound their own output and the server retains its default cap.
        "timeoutMs":limit,
        "env":{(INPUT):STANDARD.encode(input)},
    });
    if *cancel.borrow() {
        return Err("Task cancelled.".into());
    }
    let lifetime = marker(&id)?;
    let request = client.request(g, "command/exec", params);
    tokio::pin!(request);
    // Bound this request below the shared transport timeout. On cancellation
    // retain the caller's lease/gate until the worker exits or times out.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(limit + 5000);
    tokio::select! {
        biased;
        _ = cancel.changed() => (),
        _ = tokio::time::sleep_until(deadline) => (),
        result = &mut request => return reply(result.map_err(|_| UNCERTAIN)?),
    }
    drop(lifetime);
    let stop = client.request(g, "command/exec/terminate", json!({"processId":id}));
    let _ = timeout(Duration::from_secs(1), stop).await;
    let _ = tokio::time::timeout_at(deadline, request).await;
    Err(UNCERTAIN.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standalone_policy_never_inherits_extra_roots_or_network() {
        let write = json!({"type":"workspaceWrite","networkAccess":true,"writableRoots":["C:/"]});
        let read = json!({"type":"readOnly","networkAccess":false});
        for name in ["zero_read", "zero_search"] {
            assert_eq!(narrow(&write, name).unwrap(), read);
        }
        assert_eq!(narrow(&read, "zero_shell").unwrap(), read);
        assert!(narrow(&read, "zero_edit").is_err());
        for name in ["zero_shell", "zero_edit"] {
            let p = narrow(&write, name).unwrap();
            assert_eq!(p["type"], "workspaceWrite");
            assert_eq!(p["networkAccess"], false);
            assert_eq!(p["writableRoots"], json!([]));
            assert_eq!(p["excludeTmpdirEnvVar"], true);
            assert_eq!(p["excludeSlashTmp"], true);
        }
        for kind in ["externalSandbox", "dangerFullAccess", "unknown"] {
            assert!(narrow(&json!({"type":kind}), "zero_read").is_err());
        }
        assert!(narrow(&write, "unknown").is_err());
    }

    #[test]
    fn marker_lifetime_and_independent_ids() {
        let id = uid();
        let name = marker_name(&id);
        let guard = marker(&id).unwrap();
        assert!(running(&name));
        assert!(!running(&marker_name(&uid())));
        drop(guard);
        assert!(!running(&name));
    }

    #[test]
    fn matching_permissions_allow_verified_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("message.txt");
        std::fs::write(&file, "first").unwrap();
        let cancel = watch::channel(false).1;
        let read = files::restricted(
            dir.path(),
            "zero_read",
            json!({"paths":["message.txt"]}),
            &cancel,
        )
        .unwrap();
        let args = json!({"path":"message.txt","sha256":read[0]["sha256"],
            "edits":[{"old":"first","new":"last"}]});
        let saved = files::restricted(dir.path(), "zero_edit", args.clone(), &cancel).unwrap();
        assert_eq!(saved["verified"], true);
        assert!(files::restricted(dir.path(), "zero_edit", args, &cancel).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "last");
    }

    #[tokio::test]
    async fn one_shot_shell_reports_stderr_exit_code_and_limits() {
        let root = std::env::current_dir().unwrap();
        let result = shell::restricted(
            &root,
            json!({"command":"Write-Output 'one'; Write-Error 'two'; exit 7"}),
        )
        .await
        .unwrap();
        assert_eq!(result["success"], false);
        assert_eq!(result["exitCode"], 7);
        assert_eq!(result["reused"], false);
        let out = result["output"].as_str().unwrap();
        assert!(out.contains("one") && out.contains("two"));
        assert!(
            shell::restricted(&root, json!({"command":"echo nope","timeoutMs":45001}))
                .await
                .is_err()
        );
    }

    #[test]
    fn malformed_or_incomplete_response_cannot_report_success() {
        let stdout = serde_json::to_string(&Ok::<_, String>(json!({"verified":true}))).unwrap();
        assert_eq!(
            reply(json!({"exitCode":0,"stdout":stdout})).unwrap()["verified"],
            true
        );
        assert_eq!(
            reply(json!({"exitCode":1,"stdout":stdout})).unwrap_err(),
            UNCERTAIN
        );
        assert_eq!(
            reply(json!({"exitCode":0,"stdout":"{"})).unwrap_err(),
            UNCERTAIN
        );
    }
}
