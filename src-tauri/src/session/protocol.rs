//! One stdio app-server per client. A generation is never reused, including after
//! a failed handshake. The caller decides how to reconcile interrupted requests.
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{mpsc, oneshot, watch},
    time::timeout,
};

const FRAME_LIMIT: usize = 16 * 1024 * 1024;
const LOST: &str = "Lost contact with Codex. Check the thread and workspace before trying again.";
const INVALID: &str = "Incompatible Codex response. Update the Codex CLI and reconnect.";
const EXPIRED: &str = "Codex unavailable. This session expired. Reconnect to continue.";

pub enum Event {
    Message {
        generation: u64,
        method: String,
        id: Option<Value>,
        params: Value,
    },
    Closed {
        generation: u64,
        reason: String,
    },
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

struct Inner {
    profile: Option<PathBuf>,
    events: mpsc::Sender<Event>,
    startup: tokio::sync::Mutex<()>,
    state: Mutex<State>,
    #[cfg(test)]
    fixture: Option<&'static str>,
}

#[derive(Default)]
struct State {
    generation: u64,
    starting: Weak<Connection>,
    connection: Option<Arc<Connection>>,
    version: Option<String>,
    quitting: bool,
}

struct Connection {
    generation: u64,
    next_id: AtomicU64,
    output: mpsc::Sender<Frame>,
    stop: watch::Sender<Option<&'static str>>,
}

type Reply = oneshot::Sender<Result<Value, String>>;
type Pending = Mutex<HashMap<u64, Reply>>;

struct Frame {
    body: Value,
    // Only requests wait for a response. Answers and notifications acknowledge a flush.
    request_id: Option<u64>,
    reply: Reply,
}

impl Client {
    pub fn new(events: mpsc::Sender<Event>) -> Self {
        Self(Arc::new(Inner {
            profile: None,
            events,
            startup: tokio::sync::Mutex::new(()),
            state: Mutex::new(State::default()),
            #[cfg(test)]
            fixture: None,
        }))
    }

    pub(super) fn isolated(events: mpsc::Sender<Event>, dir: &Path) -> Self {
        let mut client = Self::new(events);
        Arc::get_mut(&mut client.0).unwrap().profile = Some(dir.to_owned());
        client
    }

    #[cfg(test)]
    pub(super) fn with_fixture(events: mpsc::Sender<Event>, script: &'static str) -> Self {
        let mut client = Self::new(events);
        Arc::get_mut(&mut client.0).unwrap().fixture = Some(script);
        client
    }

    pub fn version(&self) -> Option<String> {
        self.0.state.lock().unwrap().version.clone()
    }

    pub async fn connect(&self) -> Result<u64, String> {
        #[cfg(test)]
        if let Some(script) = self.0.fixture {
            return self.connect_with(move || Ok(tests::fixture(script))).await;
        }
        if env::var("ZERO_BENCH").is_ok_and(|mode| mode.eq_ignore_ascii_case("C")) {
            return Err("Codex unavailable in the offline benchmark.".into());
        }
        let dir = self.0.profile.clone();
        self.connect_with(move || codex_command(dir.as_deref()))
            .await
    }

    pub(super) async fn connect_workspace(&self, root: PathBuf) -> Result<u64, String> {
        let dir = self.0.profile.clone();
        self.connect_with(move || {
            let mut command = codex_command(dir.as_deref())?;
            command.current_dir(root);
            Ok(command)
        })
        .await
    }

    async fn connect_with(
        &self,
        command: impl FnOnce() -> Result<Command, String> + Send + 'static,
    ) -> Result<u64, String> {
        let _startup = self.0.startup.lock().await;
        let generation = {
            let mut state = self.0.state.lock().unwrap();
            if state.quitting {
                return Err(EXPIRED.into());
            }
            if state.connection.as_ref().is_some_and(|c| c.live()) {
                return Ok(state.generation);
            }
            state.connection = None;
            state.version = None;
            state.generation += 1;
            state.generation
        };
        let process = tokio::task::spawn_blocking(move || spawn(command()?))
            .await
            .map_err(|_| "Codex unavailable. Could not start the process supervisor.")??;
        let (output, frames) = mpsc::channel(32);
        let (stop, stopped) = watch::channel(None);
        let connection = Arc::new(Connection {
            generation,
            next_id: AtomicU64::new(1),
            output,
            stop,
        });
        {
            // Quit can race either the blocking spawn or the async handshake.
            // A cancelled startup future must not leave an uninitialized child.
            let mut state = self.0.state.lock().unwrap();
            if state.quitting {
                return Err(EXPIRED.into());
            }
            state.starting = Arc::downgrade(&connection);
        }
        tokio::spawn(supervise(
            process,
            generation,
            self.0.events.clone(),
            frames,
            stopped,
        ));

        let hello = json!({
            "clientInfo": {"name":"zero", "title":"Zero", "version":env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi":true}
        });
        let handshake = connection
            .request("initialize", hello)
            .await
            .map_err(|e| format!("Could not initialize Codex. {e}"))?;
        let agent = handshake["userAgent"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(INVALID)?;
        let version = agent.split_whitespace().find_map(|token| {
            let (_, version) = token.split_once('/')?;
            (version.starts_with(|c: char| c.is_ascii_digit()) && version.len() < 64)
                .then(|| version.to_owned())
        });
        connection
            .write(json!({"method":"initialized"}), None)
            .await?;
        let mut state = self.0.state.lock().unwrap();
        if state.quitting || !connection.live() {
            return Err(EXPIRED.into());
        }
        state.version = version;
        state.starting = Weak::new();
        state.connection = Some(connection);
        Ok(generation)
    }

    fn connection(&self, generation: u64) -> Result<Arc<Connection>, String> {
        self.0
            .state
            .lock()
            .unwrap()
            .connection
            .as_ref()
            .filter(|conn| conn.generation == generation && conn.live())
            .cloned()
            .ok_or_else(|| EXPIRED.into())
    }

    pub async fn request(
        &self,
        generation: u64,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        self.connection(generation)?.request(method, params).await
    }

    // A background sample must never retire the shared connection on timeout.
    // Stop only the specific sample on this exact generation.
    pub(super) async fn sample(
        &self,
        generation: u64,
        params: Value,
        cancelled: oneshot::Receiver<()>,
    ) -> Option<Value> {
        let conn = self.connection(generation).ok()?;
        let id = conn.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = json!({"id":id,"method":"thread/sample","params":params});
        tokio::select! {
            biased;
            _ = cancelled => (),
            _ = tokio::time::sleep(Duration::from_secs(12)) => (),
            result = conn.write(frame, Some(id)) => return result.ok(),
        }
        let cancel = conn.request("thread/sample/cancel", json!({"requestId":id}));
        let _ = timeout(Duration::from_secs(1), cancel).await;
        None
    }

    pub async fn respond(
        &self,
        generation: u64,
        id: Value,
        result: Result<Value, String>,
    ) -> Result<(), String> {
        if !id.is_string() && !id.is_i64() {
            return Err("Codex unavailable. Invalid request ID.".into());
        }
        let frame = match result {
            Ok(result) => json!({"id":id,"result":result}),
            Err(message) => json!({"id":id,"error":{"code":-32601,"message":message}}),
        };
        self.connection(generation)?
            .write(frame, None)
            .await
            .map(|_| ())
    }

    pub fn shutdown(&self) {
        let mut state = self.0.state.lock().unwrap();
        state.quitting = true;
        if let Some(conn) = state.connection.take().or_else(|| state.starting.upgrade()) {
            let _ = conn.stop.send(Some("Zero is closing."));
        }
    }
}

impl Connection {
    fn live(&self) -> bool {
        !self.stop.is_closed() && self.stop.borrow().is_none()
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.write(json!({"method":method, "params":params, "id":id}), Some(id))
            .await
    }

    async fn write(&self, body: Value, request_id: Option<u64>) -> Result<Value, String> {
        let wait = if body["method"] == "initialize" {
            20
        } else {
            60
        };
        let (reply, result) = oneshot::channel();
        let exchange = async {
            self.output
                .send(Frame {
                    body,
                    request_id,
                    reply,
                })
                .await
                .map_err(|_| EXPIRED)?;
            result.await.map_err(|_| LOST)?
        };
        match timeout(Duration::from_secs(wait), exchange).await {
            Ok(result) => result,
            Err(_) => {
                // A delayed turn/start or approval can still execute. Retire the
                // entire generation and never resend a frame on a new connection.
                let reason =
                    "Codex timed out. Check the workspace and reconnect to review the thread.";
                let _ = self.stop.send(Some(reason));
                Err(reason.into())
            }
        }
    }
}

async fn supervise(
    Process { mut child, job }: Process,
    generation: u64,
    events: mpsc::Sender<Event>,
    frames: mpsc::Receiver<Frame>,
    mut stopped: watch::Receiver<Option<&'static str>>,
) {
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let pending = Pending::default();
    let reason = {
        let read = read_frames(BufReader::new(stdout), generation, &events, &pending);
        tokio::pin!(read);
        tokio::select! {
            biased;
            _ = stopped.changed() => stopped.borrow().unwrap_or("Session closed."),
            error = write_frames(stdin, frames, &pending) => error,
            error = &mut read => error,
            _ = child.wait() => {
                // A successful final frame may still be sitting in the pipe.
                timeout(Duration::from_secs(2), read).await.unwrap_or(LOST)
            }
        }
    };
    drop(stopped);
    drop(job);
    let _ = child.kill().await;
    drop(pending);
    let _ = events
        .send(Event::Closed {
            generation,
            reason: reason.into(),
        })
        .await;
}

async fn write_frames(
    mut output: ChildStdin,
    mut frames: mpsc::Receiver<Frame>,
    pending: &Pending,
) -> &'static str {
    while let Some(Frame {
        body,
        request_id,
        reply,
    }) = frames.recv().await
    {
        if reply.is_closed() {
            continue;
        }
        let Ok(mut bytes) = serde_json::to_vec(&body) else {
            return INVALID;
        };
        if bytes.len() > FRAME_LIMIT {
            let _ = reply.send(Err(
                "Codex unavailable. Request exceeds 16 MiB. Reduce the input size.".into(),
            ));
            continue;
        }
        bytes.push(b'\n');
        let ack = if let Some(id) = request_id {
            pending.lock().unwrap().insert(id, reply);
            None
        } else {
            Some(reply)
        };
        if output.write_all(&bytes).await.is_err() || output.flush().await.is_err() {
            return LOST;
        }
        if let Some(reply) = ack {
            let _ = reply.send(Ok(Value::Null));
        }
    }
    "Session closed."
}

async fn read_frames(
    mut input: impl AsyncBufRead + Unpin,
    generation: u64,
    events: &mpsc::Sender<Event>,
    pending: &Pending,
) -> &'static str {
    let mut bytes = Vec::new();
    loop {
        let Ok(chunk) = input.fill_buf().await else {
            return LOST;
        };
        if chunk.is_empty() {
            return LOST;
        }
        let newline = chunk.iter().position(|c| *c == b'\n');
        let count = newline.unwrap_or(chunk.len());
        if bytes.len() + count > FRAME_LIMIT {
            return "Codex sent more than 16 MiB in one message. Reconnect and load a smaller page.";
        }
        bytes.extend_from_slice(&chunk[..count]);
        input.consume(count + usize::from(newline.is_some()));
        if newline.is_none() {
            continue;
        }
        let Ok(Value::Object(mut frame)) = serde_json::from_slice(&bytes) else {
            return INVALID;
        };
        bytes.clear();
        if bytes.capacity() > 65536 {
            bytes = Vec::new();
        }
        let id = frame.remove("id");
        if let Some(method) = frame.remove("method") {
            let Value::String(method) = method else {
                return INVALID;
            };
            if id.as_ref().is_some_and(|v| !v.is_string() && !v.is_i64()) {
                return INVALID;
            }
            let params = frame.remove("params").unwrap_or(Value::Null);
            let event = Event::Message {
                generation,
                method,
                id,
                params,
            };
            if events.send(event).await.is_err() {
                return "Session closed.";
            }
            continue;
        }
        let Some(id) = id.and_then(|v| v.as_u64()) else {
            return INVALID;
        };
        let result = match (frame.remove("result"), frame.remove("error")) {
            (Some(value), None) => Ok(value),
            (None, Some(error)) if error["code"].is_i64() && error["message"].is_string() => {
                Err(rpc_error(&error))
            }
            _ => return INVALID,
        };
        if let Some(reply) = pending.lock().unwrap().remove(&id) {
            let _ = reply.send(result);
        }
    }
}

fn rpc_error(error: &Value) -> String {
    // Error data and server text can repeat arguments, credentials, or file content.
    let code = error["code"].as_i64().unwrap_or(-32603);
    let detail = match code {
        -32601 => "This feature is unavailable. Update Codex and reconnect.",
        -32602 => "Check your selected options and Codex version.",
        -32001 => "The server is busy. Check the thread before trying again.",
        _ => "Check sign-in, permissions and thread availability.",
    };
    format!("Codex rejected the request ({code}). {detail}")
}

fn codex_command(dir: Option<&Path>) -> Result<Command, String> {
    let path = env::var_os("PATH").unwrap_or_default();
    let mut paths = env::split_paths(&path).collect::<Vec<_>>();
    if let Some(home) = env::var_os("USERPROFILE") {
        paths.push(Path::new(&home).join(".bun/bin"));
        paths.push(Path::new(&home).join(".cargo/bin"));
    }
    if let Some(data) = env::var_os("APPDATA") {
        paths.push(Path::new(&data).join("npm"));
    }
    let missing =
        "Codex unavailable. Install the Windows Codex CLI and restart Zero with codex.exe on PATH.";
    let exe = paths
        .iter()
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| executable(dir))
        .ok_or(missing)?;
    let mut command = Command::new(exe);
    command.args(["app-server", "--listen", "stdio://"]);
    if let Some(dir) = dir {
        super::profile::configure(&mut command, dir)?;
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        command.current_dir(home);
    }
    Ok(command)
}

fn executable(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("codex.exe");
    let bun = dir.join("codex.bunx").is_file() || dir.ends_with(".bun/bin");
    if !bun && direct.is_file() {
        return Some(direct);
    }
    if !bun && !dir.join("codex.cmd").is_file() && !dir.join("codex.ps1").is_file() {
        return None;
    }
    // Prefer the native binary over Bun's shim. Never pass cmd or ps1 wrappers
    // to CreateProcess, which can implicitly start a command interpreter.
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let target = format!("{}-pc-windows-msvc", env::consts::ARCH);
    let platform = format!("codex-win32-{arch}");
    let packages = if bun {
        dir.join("../install/global/node_modules/@openai")
    } else {
        dir.join("node_modules/@openai")
    };
    let bundled = packages.join("codex");
    for package in [
        packages.join(&platform),
        bundled.join("node_modules/@openai").join(&platform),
        bundled,
    ] {
        let vendor = package.join("vendor").join(&target);
        for path in [vendor.join("bin/codex.exe"), vendor.join("codex/codex.exe")] {
            if path.is_file() {
                return Some(path);
            }
        }
    }
    direct.is_file().then_some(direct)
}

pub(super) struct Process {
    pub(super) child: Child,
    job: std::os::windows::io::OwnedHandle,
}

pub(super) fn spawn(command: Command) -> Result<Process, String> {
    spawn_child(command, Stdio::null())
}

// Only the isolated one-shot shell worker consumes both streams. Keep
// app-server stderr out of logs and the webview.
pub(super) fn spawn_captured(command: Command) -> Result<Process, String> {
    spawn_child(command, Stdio::piped())
}

fn spawn_child(mut command: Command, stderr: Stdio) -> Result<Process, String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::{JobObjects::*, Threading::CREATE_NO_WINDOW};

    let child = command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            format!(
                "Codex unavailable. Could not start the CLI ({:?}). Check the installation.",
                e.kind()
            )
        })?;
    let handle = child.raw_handle().ok_or(LOST)?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let failure = "Codex unavailable. Windows could not supervise the process tree. Check process restrictions.";
    // SAFETY: CreateJobObject returns a newly owned, non-inheritable handle.
    // The child and limits stay alive through the calls. On every error both
    // handles are dropped and kill_on_drop terminates the new child.
    let job = unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(failure.into());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), handle) == 0
        {
            return Err(failure.into());
        }
        job
    };
    Ok(Process { child, job })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixed, credential-free Windows fixture. Only the test child runs PowerShell.
    // Exercise real pipes, partial reads, a noisy stderr and out-of-order IDs.
    pub(super) fn fixture(script: &str) -> Command {
        let exe = Path::new(&env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let mut command = Command::new(exe);
        command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        command
    }

    const FAKE: &str = r#"
            $ErrorActionPreference = 'Stop'
            function Next-Frame { [Console]::ReadLine() | ConvertFrom-Json }
            $hello = Next-Frame
            if (($hello.method -ne 'initialize') -or !$hello.params.capabilities.experimentalApi) { exit 4 }
            [Console]::Error.WriteLine('discard me' * 20000)
            [Console]::Write('{"id":1,"result":{"user')
            [Console]::Out.Flush()
            Start-Sleep -Milliseconds 20
            [Console]::WriteLine('Agent":"zero/0.179.0 (Windows)","platformFamily":"windows","platformOs":"windows","codexHome":"C:\\fake"}}')
            if ((Next-Frame).method -ne 'initialized') { exit 5 }
            [Console]::WriteLine('{"method":"future/notification","params":{"new":true}}')
            $one = Next-Frame
            $two = Next-Frame
            [Console]::WriteLine('{"id":2,"method":"item/commandExecution/requestApproval","params":{"turnId":"a"}}')
            [Console]::WriteLine('{"id":"second","method":"item/fileChange/requestApproval","params":{"turnId":"b"}}')
            $answer = Next-Frame
            if (($answer.id -ne 2) -or ($answer.result.decision -ne 'decline')) { exit 6 }
            $unsupported = Next-Frame
            if (($unsupported.id -ne 'second') -or ($unsupported.error.code -ne -32601)) { exit 7 }
            foreach ($request in $two,$one) {
                [Console]::WriteLine((@{id=$request.id;result=$request.method} | ConvertTo-Json -Compress))
            }
            $fail = Next-Frame
            [Console]::WriteLine((@{id=$fail.id;error=@{code=-32601;message='secret input'}} | ConvertTo-Json -Compress))
            $last = Next-Frame
            [Console]::Write('{"id":')
            exit 9
        "#;

    #[tokio::test]
    async fn quit_interrupts_handshake() {
        let (events, mut rx) = mpsc::channel(2);
        let client = Client::with_fixture(
            events,
            r#"
            $hello = [Console]::ReadLine()
            [Console]::WriteLine('{"method":"initializing"}')
            $wait = [Console]::ReadLine()
        "#,
        );
        let startup = client.connect();
        let quit = async {
            assert!(matches!(rx.recv().await, Some(Event::Message { .. })));
            client.shutdown();
            assert!(matches!(
                rx.recv().await,
                Some(Event::Closed { reason, .. }) if reason == "Zero is closing."
            ));
        };
        let (result, ()) = timeout(Duration::from_secs(30), async {
            tokio::join!(startup, quit)
        })
        .await
        .expect("shutdown waited for the handshake deadline");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn multiplexes_replies_and_retires_lost_generations() {
        timeout(Duration::from_secs(60), async {
            let (events, mut rx) = mpsc::channel(4);
            let client = Client::with_fixture(events, FAKE);
            let (first, second) = tokio::join!(client.connect(), client.connect());
            let generation = first.unwrap();
            assert_eq!(generation, second.unwrap());
            assert_eq!(client.version().as_deref(), Some("0.179.0"));
            let Some(Event::Message {
                method,
                id: None,
                params,
                ..
            }) = rx.recv().await
            else {
                panic!("missing notification")
            };
            assert_eq!(method, "future/notification");
            assert_eq!(params["new"], true);
            let decisions = async {
                for (expected, turn) in [(json!(2), "a"), (json!("second"), "b")] {
                    let Some(Event::Message {
                        generation: g,
                        id: Some(id),
                        params,
                        ..
                    }) = rx.recv().await
                    else {
                        panic!("missing server request")
                    };
                    assert_eq!((g, &id), (generation, &expected));
                    assert_eq!(params["turnId"], turn);
                    let answer = if turn == "a" {
                        Ok(json!({"decision":"decline"}))
                    } else {
                        Err("Unsupported".into())
                    };
                    client.respond(generation, id, answer).await.unwrap();
                }
            };
            let (a, b, ()) = tokio::join!(
                client.request(generation, "account/read", json!({})),
                client.request(generation, "model/list", json!({})),
                decisions,
            );
            assert_eq!(a.unwrap(), "account/read");
            assert_eq!(b.unwrap(), "model/list");
            let err = client
                .request(generation, "thread/goal/get", json!({}))
                .await
                .unwrap_err();
            assert!(err.starts_with("Codex rejected") && !err.contains("secret"));
            let lost = client
                .request(generation, "turn/start", json!({}))
                .await
                .unwrap_err();
            assert_eq!(lost, LOST);
            assert!(
                matches!(rx.recv().await, Some(Event::Closed { generation:g, .. }) if g==generation)
            );
            let replacement = client.connect().await.unwrap();
            assert_ne!(replacement, generation);
            assert_eq!(
                client
                    .respond(generation, json!(2), Ok(Value::Null))
                    .await
                    .unwrap_err(),
                EXPIRED
            );
            assert_eq!(
                client
                    .request(generation, "turn/start", json!({}))
                    .await
                    .unwrap_err(),
                EXPIRED
            );
            client.shutdown();
            assert_eq!(client.connect().await.unwrap_err(), EXPIRED);
            while let Some(event) = rx.recv().await {
                if let Event::Closed { generation: g, .. } = event {
                    assert_eq!(replacement, g);
                    break;
                }
            }
        })
        .await
        .expect("child stalled");
    }

    #[tokio::test]
    async fn rejects_corrupt_frames_without_exposing_content() {
        let (events, _rx) = mpsc::channel(1);
        let pending = Pending::default();
        assert_eq!(
            read_frames(&b"secret\n"[..], 1, &events, &pending).await,
            INVALID
        );
        let bad_id = &br#"{"id":false,"method":"unsafe"}"#;
        let mut bytes = bad_id.to_vec();
        bytes.push(b'\n');
        assert_eq!(read_frames(&bytes[..], 1, &events, &pending).await, INVALID);
        let large = vec![b'x'; FRAME_LIMIT + 1];
        assert!(read_frames(&large[..], 1, &events, &pending)
            .await
            .contains("16 MiB"));
    }

    #[test]
    fn resolves_windows_package_layouts_without_executing_wrappers() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("工具 space");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("codex.cmd"), []).unwrap();
        assert_eq!(executable(&bin), None);
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let package = bin.join(format!("node_modules/@openai/codex/node_modules/@openai/codex-win32-{arch}/vendor/{}-pc-windows-msvc/bin", env::consts::ARCH));
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("codex.exe"), []).unwrap();
        assert_eq!(executable(&bin), Some(package.join("codex.exe")));
        std::fs::remove_file(bin.join("codex.cmd")).unwrap();
        assert_eq!(executable(&bin), None);
        std::fs::write(bin.join("codex.exe"), []).unwrap();
        assert_eq!(executable(&bin), Some(bin.join("codex.exe")));
    }
}
