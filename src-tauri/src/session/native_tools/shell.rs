//! A PowerShell process is reused only within one live full-access run.
//! Dropping an in-flight future drops the process and its Windows
//! job, so a timeout or cancellation cannot leave a command for the next call.
use super::super::protocol;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdout, Command},
    sync::oneshot,
};
use uuid::Uuid;

const LIMIT: usize = 64 * 1024;
const LOST: &str =
    "PowerShell stopped responding. Effects unknown. Inspect the workspace before retrying.";

// CREATE_NO_WINDOW covers PowerShell itself, not programs started by a script.
// Supply a default, preserving explicit styles and the mutually exclusive
// -NoNewWindow switch. This preference lives only in the agent process.
const LAUNCH_DEFAULTS: &str = r#"$PSDefaultParameterValues['Start-Process:WindowStyle'] = {
    if ($args[0].BoundParameters -notcontains 'NoNewWindow') { 'Hidden' }
}
"#;

fn encoded(script: &str) -> String {
    // A one-shot script can have a mandatory PowerShell prolog. Never
    // invalidate a using statement or turn a param block into a command.
    let first = script
        .lines()
        .map(str::trim_start)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or_default();
    let prolog = first
        .trim_start_matches('[')
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or_default();
    let defaults = if prolog.eq_ignore_ascii_case("CmdletBinding")
        || first.starts_with("<#")
        || prolog.eq_ignore_ascii_case("using")
        || prolog.eq_ignore_ascii_case("param")
    {
        ""
    } else {
        LAUNCH_DEFAULTS
    };
    let bytes: Vec<_> = defaults
        .encode_utf16()
        .chain(script.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    STANDARD.encode(bytes)
}

// The command is a UTF-8 payload, never interpolated into PowerShell source.
// Run in a local scope and restore the working directory for every request.
// A random trailer separates ordinary output from the final exit status.
const LOOP: &str = r#"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$reader = [Console]::In
[Console]::SetIn([IO.TextReader]::Null)
$ProgressPreference = 'SilentlyContinue'
while ($null -ne ($frame = $reader.ReadLine())) {
    $token, $location, $data = $frame.Split(':')
    $global:LASTEXITCODE = 0
    $failed = $false
    try {
        $root = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($location))
        Set-Location -LiteralPath $root -ErrorAction Stop
        [Environment]::CurrentDirectory = $root
        $body = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($data))
        $parseErrors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseInput($body, [ref]$null, [ref]$parseErrors)
        if ($parseErrors.Count) {
            $problem = $parseErrors[0]
            throw "PowerShell syntax error at line $($problem.Extent.StartLineNumber), column $($problem.Extent.StartColumnNumber). $($problem.Message) Nothing ran. Use single quotes for literal patterns and avoid Bash syntax."
        }
        foreach ($rg in $ast.FindAll({param($node) $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -in 'rg','rg.exe'}, $true)) {
            $parts = $rg.CommandElements
            for ($n = 2; $n -lt $parts.Count; $n++) {
                if ($parts[$n-1].Extent.Text -in '-g','--glob','--iglob','-e','--regexp') {continue}
                if ($parts[$n] -is [System.Management.Automation.Language.StringConstantExpressionAst] -and $parts[$n].Value -match '^[\w.-]+[\\/][^ ]*\*\.[\w]+$') {
                    throw "Invalid rg wildcard path. Nothing ran. Use zero_search with glob or rg -g '*.rs' pattern src."
                }
            }
        }
        & ($ast.GetScriptBlock()) *>&1 | ForEach-Object {
            if ($_ -is [System.Management.Automation.ErrorRecord] -and $_.FullyQualifiedErrorId -notlike 'NativeCommand*') {
                $failed = $true
            }
            $_
        } | Out-String -Stream -Width 4096 | ForEach-Object { [Console]::WriteLine($_) }
    } catch {
        $failed = $true
        [Console]::WriteLine($_.ToString())
    }
    $code = $global:LASTEXITCODE
    if ($failed -and $code -eq 0) { $code = 1 }
    [Console]::Write([string][char]10 + $token + ':' + $code + [char]10)
    [Console]::Out.Flush()
}
"#;

pub(super) fn spec() -> Value {
    json!({
        "type":"function","name":"zero_shell",
        "description":"Run one noninteractive Windows PowerShell 5.1 command at the workspace root. Keep tools headless. Start-Process defaults to a hidden window. Use zero_read and zero_search for files. Quote literal patterns with single quotes, use -LiteralPath and rg -g for wildcards. Sandboxed calls run separately with a 45 s maximum. Full access can reuse PowerShell within a turn. No profiles, services, interactive input or guaranteed state between calls. Check exitCode. Output limited to 64 KiB.",
        "inputSchema":{
            "type":"object","additionalProperties":false,"required":["command"],
            "properties":{
                "command":{"type":"string","minLength":1,"maxLength":16384},
                "writePaths":{"type":"array","minItems":1,"maxItems":16,"items":{"type":"string","minLength":1,"maxLength":8192},
                    "description":"For writable commands, declare known output files relative to the workspace. Conflicts stop the command before execution. Reservations last until turn end and do not grant permissions."},
                "timeoutMs":{"type":"integer","minimum":100,"maximum":120000,"default":30000}
            }
        }
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Args {
    command: String,
    timeout_ms: Option<u64>,
}

struct Worker {
    root: PathBuf,
    location: String,
    process: protocol::Process,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn launch(root: PathBuf) -> Result<Self, String> {
        // Windows PowerShell 5.1 can silently start in its default directory
        // when given a verbatim path. Verify the ordinary spelling first and
        // explicitly restore it inside PowerShell before running each script.
        let invalid = "The workspace path is unavailable to Windows PowerShell.";
        let path = root.to_str().ok_or(invalid)?;
        let cwd = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            path.trim_start_matches(r"\\?\").to_owned()
        };
        if !Path::new(&cwd).is_absolute()
            || Path::new(&cwd).canonicalize().map_err(|_| invalid)?
                != root.canonicalize().map_err(|_| invalid)?
        {
            return Err(invalid.into());
        }
        let mut exe = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot.")?);
        exe.push("System32/WindowsPowerShell/v1.0/powershell.exe");
        let mut command = Command::new(exe);
        command
            .current_dir(&cwd)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-EncodedCommand",
            ])
            .arg(encoded(LOOP));
        let mut process = protocol::spawn(command)
            .map_err(|_| "Unable to start a supervised PowerShell process.")?;
        let output = BufReader::new(
            process
                .child
                .stdout
                .take()
                .ok_or("Missing PowerShell stdout.")?,
        );
        Ok(Self {
            root,
            location: STANDARD.encode(cwd),
            process,
            output,
        })
    }

    async fn execute(&mut self, command: &str, token: Uuid) -> Result<(i32, String, bool), String> {
        let frame = format!(
            "{token}:{}:{}\n",
            self.location,
            STANDARD.encode(command.as_bytes())
        );
        let input = self.process.child.stdin.as_mut().ok_or(LOST)?;
        input.write_all(frame.as_bytes()).await.map_err(|_| LOST)?;
        input.flush().await.map_err(|_| LOST)?;
        read_frame(&mut self.output, &format!("{token}:")).await
    }
}

async fn read_frame(
    reader: &mut (impl AsyncBufRead + Unpin),
    marker: &str,
) -> Result<(i32, String, bool), String> {
    let mut output = Vec::new();
    let mut chunk = Vec::new();
    let mut start = true;
    let mut clipped = false;
    loop {
        // Limit each read even when a child prints megabytes with no newline.
        // Drain the rest of the frame to keep the next command synchronized.
        chunk.clear();
        if (&mut *reader)
            .take(8192)
            .read_until(b'\n', &mut chunk)
            .await
            .map_err(|_| LOST)?
            == 0
        {
            return Err(LOST.into());
        }
        if start && chunk.starts_with(marker.as_bytes()) {
            let code = std::str::from_utf8(&chunk[marker.len()..])
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .ok_or(LOST)?;
            // The trailer's initial LF is separate from the command output.
            if !clipped {
                output.pop();
            }
            let text = String::from_utf8_lossy(&output[..output.len().min(LIMIT)]).into_owned();
            return Ok((code, text, clipped));
        }
        start = chunk.ends_with(b"\n");
        let keep = chunk.len().min(LIMIT + 1 - output.len());
        output.extend_from_slice(&chunk[..keep]);
        clipped |= keep < chunk.len();
    }
}

struct Slot {
    token: Uuid,
    idle: Option<Worker>,
    cancel: Option<oneshot::Sender<()>>,
}
static SHELLS: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Mutex::default);

pub(super) fn close(run: &str) {
    SHELLS.lock().unwrap().remove(run);
}
pub(super) fn shutdown() {
    SHELLS.lock().unwrap().clear();
}

// Own a reservation while the command is in flight. A new call can't inherit
// a busy shell or a partially read frame, even if the caller drops this future.
struct Reservation<'a>(&'a str, Uuid);
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut pool = SHELLS.lock().unwrap();
        if pool
            .get(self.0)
            .is_some_and(|s| s.token == self.1 && s.idle.is_none())
        {
            pool.remove(self.0);
        }
    }
}

async fn capture(mut pipe: impl tokio::io::AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    (&mut pipe)
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut out)
        .await?;
    // Drain overlong streams too, otherwise the child can block writing.
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(out)
}

// ConstrainedLanguage blocks the .NET calls used by the persistent worker.
// The restricted process executes one script after the static launch defaults.
// Dropping the future also closes its kill-on-close job.
pub(super) async fn restricted(root: &Path, args: Value) -> Result<Value, String> {
    let args: Args = serde_json::from_value(args).map_err(|_| "Invalid shell arguments.")?;
    let timeout = args.timeout_ms.unwrap_or(30000);
    if args.command.trim().is_empty()
        || args.command.len() > 16384
        || args.command.contains('\0')
        || !(100..=45000).contains(&timeout)
        || !root.is_absolute()
    {
        return Err("Invalid sandboxed command, workspace or timeout.".into());
    }
    let mut exe = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot.")?);
    exe.push("System32/WindowsPowerShell/v1.0/powershell.exe");
    // Bound the complete payload below the Windows command-line limit.
    let script = encoded(&args.command);
    if script.len() > 32_000 {
        return Err(
            "Sandboxed PowerShell input too long. Split the script into shorter commands.".into(),
        );
    }
    // Keep the helper's already verified cwd. PowerShell can silently ignore
    // a verbatim path passed to current_dir on Windows.
    let mut command = Command::new(exe);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-OutputFormat",
            "Text",
            "-EncodedCommand",
        ])
        .arg(script);
    let mut child = protocol::spawn_captured(command).map_err(|_| {
        "Sandboxed PowerShell could not start. Check the workspace before retrying."
    })?;
    drop(child.child.stdin.take());
    let stdout = child.child.stdout.take().ok_or(LOST)?;
    let stderr = child.child.stderr.take().ok_or(LOST)?;
    let work = async { tokio::try_join!(child.child.wait(), capture(stdout), capture(stderr)) };
    let (status, mut output, errors) = tokio::time::timeout(Duration::from_millis(timeout), work)
        .await
        .map_err(|_| "Shell timed out. Effects unknown. Inspect before retrying.")?
        .map_err(|_| LOST)?;
    output.extend_from_slice(&errors);
    let truncated = output.len() > LIMIT;
    output.truncate(LIMIT);
    Ok(
        json!({"success":status.success(), "exitCode":status.code().unwrap_or(-1),
        "output":String::from_utf8_lossy(&output), "truncated":truncated, "reused":false}),
    )
}

pub(super) async fn run(run: &str, root: &Path, args: &Value) -> Result<Value, String> {
    let args: Args =
        serde_json::from_value(args.clone()).map_err(|_| "Invalid shell arguments.")?;
    let timeout = args.timeout_ms.unwrap_or(30000);
    if args.command.trim().is_empty()
        || args.command.len() > 16384
        || args.command.contains('\0')
        || !(100..=120000).contains(&timeout)
        || !root.is_absolute()
    {
        return Err("Invalid shell command, workspace or timeout.".into());
    }
    let token = Uuid::new_v4();
    let (cancel, cancelled) = oneshot::channel();
    let previous = {
        let mut pool = SHELLS.lock().unwrap();
        if pool.get(run).is_some_and(|s| s.cancel.is_some()) {
            return Err("A shell command is already running for this turn.".into());
        }
        pool.insert(
            run.to_owned(),
            Slot {
                token,
                idle: None,
                cancel: Some(cancel),
            },
        )
        .and_then(|s| s.idle)
        .filter(|w| w.root == root)
    };
    let _reservation = Reservation(run, token);
    let work = async {
        let reused = previous.is_some();
        let mut worker = match previous {
            Some(worker) => worker,
            None => {
                let cwd = root.to_owned();
                tokio::task::spawn_blocking(move || Worker::launch(cwd))
                    .await
                    .map_err(|_| "PowerShell startup failed.")??
            }
        };
        let (code, output, truncated) = worker.execute(&args.command, token).await?;
        let mut pool = SHELLS.lock().unwrap();
        if let Some(slot) = pool.get_mut(run).filter(|s| s.token == token) {
            slot.idle = Some(worker);
            slot.cancel = None;
            let key = run.to_owned();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(45)).await;
                let mut pool = SHELLS.lock().unwrap();
                if pool.get(&key).is_some_and(|s| s.token == token) {
                    pool.remove(&key);
                }
            });
        }
        Ok(
            json!({"exitCode":code,"success":code==0,"output":output,"truncated":truncated,"reused":reused}),
        )
    };
    tokio::select! {
        biased;
        _ = cancelled => Err("Shell cancelled. Effects unknown. Check the workspace before retrying.".into()),
        result = tokio::time::timeout(Duration::from_millis(timeout),work) =>
            result.map_err(|_| "Shell timed out. Effects unknown. Check the workspace before retrying.")?,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn output_limit_keeps_a_fresh_frame_boundary() {
        let mut bytes = vec![b'x'; LIMIT * 3];
        bytes.extend_from_slice(b"\nfirst:0\nok\nnext:-1\n");
        let mut reader = &bytes[..];
        let (code, output, truncated) = read_frame(&mut reader, "first:").await.unwrap();
        assert!(truncated && code == 0 && output.len() == LIMIT);
        assert_eq!(
            read_frame(&mut reader, "next:").await.unwrap(),
            (-1, "ok".into(), false)
        );
        assert!(read_frame(&mut reader, "missing:").await.is_err());
    }

    #[tokio::test]
    async fn background_launch_defaults_respect_explicit_window_choices() {
        // Exercise PowerShell's parameter binder without opening any windows.
        let probe = json!({"command":r#"
function Get-ZeroLaunchStyle {
    [CmdletBinding()]param([string]$WindowStyle, [switch]$NoNewWindow)
    if ($WindowStyle) { $WindowStyle } else { 'unset' }
}
$PSDefaultParameterValues['Get-ZeroLaunchStyle:WindowStyle'] = $PSDefaultParameterValues['Start-Process:WindowStyle']
Get-ZeroLaunchStyle
Get-ZeroLaunchStyle -NoNewWindow
Get-ZeroLaunchStyle -WindowStyle Normal
"#});
        let root = std::env::current_dir().unwrap();
        let id = Uuid::new_v4().to_string();
        let persistent = run(&id, &root, &probe).await.unwrap();
        close(&id);
        let declaration = json!({"command":"param([int]$n=7)\nWrite-Output $n"});
        let out = restricted(&root, declaration).await.unwrap();
        // The restricted worker appends stderr, including first-use progress XML.
        assert_eq!(out["success"], true, "{out}");
        assert_eq!(out["output"].as_str().unwrap().lines().next(), Some("7"));
        for output in [persistent, restricted(&root, probe).await.unwrap()] {
            assert_eq!(output["success"], true, "{output}");
            assert_eq!(
                output["output"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .take(3)
                    .collect::<Vec<_>>(),
                ["Hidden", "unset", "Normal"]
            );
        }
    }

    #[tokio::test]
    async fn checks_the_whole_script_before_running() {
        let tmp = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4().to_string();
        for script in [
            "Set-Content marker x; Write-Output '",
            "Set-Content marker x; rg test src/*.rs",
        ] {
            let result = run(&id, tmp.path(), &json!({"command":script}))
                .await
                .unwrap();
            assert_eq!(result["success"], false, "{result}");
            assert!(
                result["output"].as_str().unwrap().contains("Nothing ran"),
                "{result}"
            );
            assert!(!tmp.path().join("marker").exists());
        }
        close(&id);
    }

    #[tokio::test]
    async fn reuse_is_scoped_to_the_run_and_workspace() {
        let run_id = Uuid::new_v4().to_string();
        let other = Uuid::new_v4().to_string();
        let tmp = tempfile::tempdir().unwrap();
        let root = &tmp.path().canonicalize().unwrap();
        let sub = root.join("nested");
        fs::create_dir(&sub).unwrap();
        let first = run(
            &run_id,
            root,
            &json!({"command":"$PID; Set-Location nested"}),
        )
        .await
        .unwrap();
        let again = run(
            &run_id,
            root,
            &json!({"command":"$PID\nTest-Path 'nested'"}),
        )
        .await
        .unwrap();
        assert_eq!(first["reused"], false);
        assert_eq!(again["reused"], true);
        let pid = first["output"].as_str().unwrap().trim();
        assert!(pid.parse::<u32>().is_ok());
        assert_eq!(
            again["output"]
                .as_str()
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [pid, "True"]
        );
        let second = run(&other, root, &json!({"command":"$PID"})).await.unwrap();
        assert_eq!(second["reused"], false);
        assert_ne!(first["output"], second["output"]);
        close(&other);
        let moved = run(&run_id, &sub, &json!({"command":"throw 'fixture error'"}))
            .await
            .unwrap();
        close(&run_id);
        assert_eq!(moved["reused"], false);
        assert_eq!(moved["success"], false);
        assert!(moved["output"].as_str().unwrap().contains("fixture error"));
    }

    #[tokio::test]
    async fn two_runs_in_one_workspace_can_execute_at_the_same_time() {
        let tmp = tempfile::tempdir().unwrap();
        let a = Uuid::new_v4().to_string();
        let b = Uuid::new_v4().to_string();
        // Each command must see the other's marker before either can finish.
        // No timing comparison against PowerShell startup is needed.
        let barrier = |own: &str, peer: &str| {
            json!({"command":format!(
                "Set-Content -LiteralPath {own} -Value $PID; while (!(Test-Path -LiteralPath {peer})) {{ Start-Sleep -Milliseconds 25 }}; $PID"),
                "timeoutMs":10000})
        };
        let first = barrier("one", "two");
        let second = barrier("two", "one");
        let (first, second) =
            tokio::join!(run(&a, tmp.path(), &first), run(&b, tmp.path(), &second));
        close(&a);
        close(&b);
        let (first, second) = (first.unwrap(), second.unwrap());
        assert_eq!(first["success"], true);
        assert_eq!(second["success"], true);
        assert_ne!(first["output"], second["output"]);
    }

    #[tokio::test]
    async fn timeout_discards_worker_without_replaying() {
        let id = Uuid::new_v4().to_string();
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path();
        run(&id, cwd, &json!({"command":"$PID"})).await.unwrap();
        let failed = run(
            &id,
            cwd,
            &json!({
                "command":"Add-Content -LiteralPath trace -Value once; Start-Sleep 20",
                "timeoutMs":1200
            }),
        )
        .await
        .unwrap_err();
        assert!(failed.contains("timed out"));
        assert!(!SHELLS.lock().unwrap().contains_key(&id));
        let next = run(&id, cwd, &json!({"command":"$PID"})).await.unwrap();
        assert_eq!(next["reused"], false);
        let command = json!({"command":"Start-Sleep 20"});
        let waiting = run(&id, cwd, &command);
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            result = &mut waiting => panic!("Expected a pending command, got {result:?}"),
            _ = tokio::time::sleep(Duration::from_millis(100)) => close(&id),
        }
        assert!(waiting.await.unwrap_err().contains("cancelled"));
        assert!(!SHELLS.lock().unwrap().contains_key(&id));
        assert_eq!(
            fs::read_to_string(cwd.join("trace"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}
