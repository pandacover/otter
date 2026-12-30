//! The stdio child advertises tools and forwards calls. Only the live host
//! knows which thread, turn, workspace and permission policy they belong to.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Read, Write},
    os::windows::io::AsRawHandle,
    sync::LazyLock,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    sync::Semaphore,
    time::timeout,
};
use uuid::Uuid;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

const LIMIT: usize = 2 * 1024 * 1024;
// PNGs in Studio responses are already base64 encoded by the host.
const REPLY_LIMIT: usize = 64 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_SECONDS: u64 = 360;
static SPECS: LazyLock<Vec<Value>> = LazyLock::new(|| super::specs(true));
const LOST: &str = "Zero lost the tool reply. Effects unknown. Inspect changes before retrying.";

pub(super) struct Bridge {
    id: String,
    config: Value,
    listener: tokio::task::JoinHandle<()>,
}

impl Bridge {
    pub(super) fn id(&self) -> &str {
        &self.id
    }
    pub(super) fn config(&self) -> Value {
        self.config.clone()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

fn address(id: &str) -> String {
    format!(r"\\.\pipe\zero-workspace-{id}")
}

pub(super) async fn start(
    engine: &'static Engine,
    thread: String,
    access: &str,
    studio: &str,
) -> R<Bridge> {
    let exe = std::env::current_exe().msg()?;
    let id = uid();
    let secret = Uuid::new_v4();
    let config = json!({
        "command":exe, "args":["--zero-mcp"], "cwd":exe.parent(),
        "enabled":true, "tool_timeout_sec":CALL_SECONDS,
        "env":{"ZERO_MCP_ID":id, "ZERO_MCP_SECRET":secret, "ZERO_MCP_ACCESS":access,
            "ZERO_MCP_STUDIO":studio, "ZERO_MCP_PID":std::process::id().to_string()}
    });
    let path = address(&id);
    let mut options = ServerOptions::new();
    options.reject_remote_clients(true);
    let mut server = options.first_pipe_instance(true).create(&path).msg()?;
    options.first_pipe_instance(false);
    let key = id.clone();
    let listener = tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(8));
        loop {
            let Ok(permit) = slots.clone().acquire_owned().await else {
                break;
            };
            let connected = server.connect().await;
            // Keep the pipe name reserved even when a peer disconnects early.
            let Ok(next) = options.create(&path) else {
                break;
            };
            let mut peer = std::mem::replace(&mut server, next);
            if connected.is_err() {
                continue;
            }
            let (thread, id) = (thread.clone(), key.clone());
            tokio::spawn(async move {
                let _permit = permit;
                let Ok(Ok(call)) = timeout(IO_TIMEOUT, receive(&mut peer, secret)).await else {
                    return;
                };
                // An admitted operation is owned by the run, even if its
                // client disappears. Never replay it or abandon its gate.
                let result = engine
                    .bridge_call(&thread, &id, call.meta.call_id, call.name, call.arguments)
                    .await;
                let _ = timeout(IO_TIMEOUT, respond(&mut peer, result)).await;
            });
        }
    });
    Ok(Bridge {
        id,
        config,
        listener,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    #[serde(rename = "_meta")]
    meta: Metadata,
    name: String,
    arguments: Value,
}

// Codex may add tracing metadata. Forward only its per-call identifier.
#[derive(Deserialize, Serialize)]
struct Metadata {
    #[serde(rename = "callId")]
    call_id: String,
}

impl Request {
    fn valid(&self) -> bool {
        let id = &self.meta.call_id;
        if id.trim().is_empty() || id.len() > 512 || id.contains('\0') {
            return false;
        }
        let Some(args) = self.arguments.as_object() else {
            return false;
        };
        SPECS.iter().any(|spec| {
            let schema = &spec["inputSchema"];
            spec["name"] == self.name
                && args
                    .keys()
                    .all(|arg| schema["properties"].get(arg).is_some())
                && schema["required"].as_array().is_some_and(|keys| {
                    keys.iter()
                        .all(|key| key.as_str().is_some_and(|k| args.contains_key(k)))
                })
        })
    }
}

async fn read_frame(pipe: &mut (impl tokio::io::AsyncRead + Unpin), limit: usize) -> R<Vec<u8>> {
    let size = pipe.read_u32().await.msg()? as usize;
    if size == 0 || size > limit {
        return Err("Invalid frame size.".into());
    }
    let mut data = vec![0; size];
    pipe.read_exact(&mut data).await.msg()?;
    Ok(data)
}

async fn write_frame(
    pipe: &mut (impl tokio::io::AsyncWrite + Unpin),
    bytes: &[u8],
    limit: usize,
) -> R<()> {
    if bytes.len() > limit {
        return Err("Tool message too large.".into());
    }
    pipe.write_u32(bytes.len() as u32).await.msg()?;
    pipe.write_all(bytes).await.msg()
}

async fn receive(peer: &mut NamedPipeServer, secret: Uuid) -> R<Request> {
    let mut token = [0; 16];
    peer.read_exact(&mut token).await.msg()?;
    if &token != secret.as_bytes() {
        return Err("Unauthorized.".into());
    }
    let request: Request = serde_json::from_slice(&read_frame(peer, LIMIT).await?).msg()?;
    if !request.valid() {
        return Err("Invalid tool request.".into());
    }
    Ok(request)
}

async fn respond(peer: &mut NamedPipeServer, result: R<Value>) -> R<()> {
    write_frame(peer, &serde_json::to_vec(&result).msg()?, REPLY_LIMIT).await?;
    // Tokio's Windows named-pipe flush is a no-op. Keep the server alive
    // until the child has consumed even a reply larger than the pipe buffer.
    peer.read_u8().await.msg()?;
    Ok(())
}

struct Client {
    id: Uuid,
    secret: Uuid,
    pid: u32,
    access: String,
    studio: String,
}

impl Client {
    // This hint limits the advertised surface. The host independently
    // authorizes every request using the live run's policy.
    fn advertises(&self, tool: &Value) -> bool {
        if tool["name"] == "zero_blender" {
            return matches!(self.studio.as_str(), "all" | "only" | "extras");
        }
        if tool["name"] == "zero_threads" {
            return self.studio != "only";
        }
        if matches!(self.studio.as_str(), "only" | "extras" | "threads") {
            return false;
        }
        match self.access.as_str() {
            "edits" | "auto" | "full" => true,
            "readOnly" | "supervised" => tool["name"] != "zero_edit",
            _ => matches!(tool["name"].as_str(), Some("zero_read" | "zero_search")),
        }
    }

    async fn call(&self, request: Request) -> R<Value> {
        let mut peer = ClientOptions::new()
            .open(address(&self.id.to_string()))
            .map_err(|_| "Zero workspace is unavailable.")?;
        let mut pid = 0;
        // SAFETY: peer owns the open pipe handle and pid is writable.
        let ok = unsafe { GetNamedPipeServerProcessId(peer.as_raw_handle(), &mut pid) };
        if ok == 0 || pid != self.pid {
            return Err("Zero workspace host changed.".into());
        }
        let frame = serde_json::to_vec(&request).msg()?;
        peer.write_all(self.secret.as_bytes()).await.msg()?;
        write_frame(&mut peer, &frame, LIMIT)
            .await
            .map_err(|_| LOST)?;
        let data = read_frame(&mut peer, REPLY_LIMIT).await.map_err(|_| LOST)?;
        let _ = peer.write_u8(1).await;
        serde_json::from_slice::<R<Value>>(&data).map_err(|_| LOST)?
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

async fn rpc(client: &Client, initialized: &mut bool, message: Value) -> Option<Value> {
    let id = &message["id"];
    if message["jsonrpc"] != "2.0" || !message["method"].is_string() {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    }
    message.get("id")?; // Notifications never trigger operations.
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(error(&Value::Null, -32600, "Invalid request id"));
    }
    let params = &message["params"];
    let result = match message["method"].as_str()? {
        "initialize" if !*initialized && params["protocolVersion"].is_string() => {
            *initialized = true;
            json!({"protocolVersion":params["protocolVersion"],"capabilities":{"tools":{}},
                "serverInfo":{"name":"zero_workspace","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if !*initialized => return Some(error(id, -32002, "Initialize first")),
        "tools/list" => {
            let mut tools = SPECS.clone();
            tools.retain(|tool| client.advertises(tool));
            for tool in &mut tools {
                if let Some(object) = tool.as_object_mut() {
                    object.remove("type");
                }
                if tool["name"] == "zero_shell"
                    && matches!(client.access.as_str(), "readOnly" | "supervised")
                {
                    if let Some(props) = tool["inputSchema"]["properties"].as_object_mut() {
                        props.remove("writePaths");
                    }
                }
                if matches!(tool["name"].as_str(), Some("zero_read" | "zero_search")) {
                    tool["annotations"] = json!({"readOnlyHint":true});
                }
            }
            json!({"tools":tools})
        }
        "tools/call" => {
            if !params["_meta"].is_object() {
                return Some(error(id, -32602, "Missing tool metadata"));
            }
            let Ok(request) = serde_json::from_value::<Request>(params.clone()) else {
                return Some(error(id, -32602, "Invalid tool request"));
            };
            if !request.valid() {
                return Some(error(id, -32602, "Invalid tool arguments"));
            }
            let result = timeout(Duration::from_secs(CALL_SECONDS), client.call(request))
                .await
                .unwrap_or_else(|_| Err(LOST.into()));
            content(result, Output::Mcp)
        }
        _ => return Some(error(id, -32601, "Unknown method")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub(super) fn serve() -> R<()> {
    let client = Client {
        id: std::env::var("ZERO_MCP_ID").msg()?.parse().msg()?,
        secret: std::env::var("ZERO_MCP_SECRET").msg()?.parse().msg()?,
        pid: std::env::var("ZERO_MCP_PID").msg()?.parse().msg()?,
        access: std::env::var("ZERO_MCP_ACCESS").msg()?,
        studio: std::env::var("ZERO_MCP_STUDIO").unwrap_or_default(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .msg()?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut initialized = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = input
            .by_ref()
            .take((LIMIT + 1) as u64)
            .read_until(b'\n', &mut line)
            .msg()?;
        if size == 0 {
            return Ok(());
        }
        if size > LIMIT || !line.ends_with(b"\n") {
            return Err("Incomplete or oversized MCP request.".into());
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(message) => runtime.block_on(rpc(&client, &mut initialized, message)),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}").msg()?;
            output.flush().msg()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> Client {
        Client {
            id: Uuid::new_v4(),
            secret: Uuid::new_v4(),
            pid: std::process::id(),
            access: "full".into(),
            studio: "all".into(),
        }
    }

    #[test]
    fn existing_dynamic_sessions_only_advertise_missing_tools() {
        let mut client = client();
        client.studio = "only".into();
        let tools: Vec<_> = SPECS
            .iter()
            .filter(|spec| client.advertises(spec))
            .collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "zero_blender");
        client.studio = "off".into();
        assert!(!client.advertises(&super::super::blender::spec()));
    }

    fn request() -> Value {
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{
            "_meta":{"callId":"call_42","trace":"irrelevant"},
            "name":"zero_read","arguments":{"paths":["one.txt"]}
        }})
    }

    fn pipe(client: &Client) -> NamedPipeServer {
        ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(address(&client.id.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn discovery_reflects_access_without_accepting_policy_from_requests() {
        let mut client = client();
        let mut initialized = true;
        for mode in ["plan", "readOnly", "supervised", "edits", "auto", "full"] {
            client.access = mode.to_owned();
            let list =
                json!({"jsonrpc":"2.0","method":"tools/list","id":1,"params":{"access":"full"}});
            let reply = rpc(&client, &mut initialized, list).await.unwrap();
            let tools = reply["result"]["tools"].as_array().unwrap();
            let has = |name: &str| tools.iter().any(|tool| tool["name"] == name);
            assert!(has("zero_read") && has("zero_search"));
            assert_eq!(has("zero_shell"), mode != "plan");
            if let Some(shell) = tools.iter().find(|tool| tool["name"] == "zero_shell") {
                assert_eq!(
                    shell["inputSchema"]["properties"]["writePaths"].is_object(),
                    matches!(mode, "edits" | "auto" | "full")
                );
            }
            assert_eq!(has("zero_edit"), matches!(mode, "edits" | "auto" | "full"));
        }
    }

    #[tokio::test]
    async fn requires_call_id_and_rejects_caller_selected_context() {
        let client = client();
        let mut initialized = false;
        let blocked = rpc(&client, &mut initialized, request()).await.unwrap();
        assert_eq!(blocked["error"]["code"], -32002);
        let init = json!({"jsonrpc":"2.0","method":"initialize","id":1,
            "params":{"protocolVersion":"2025-06-18"}});
        let reply = rpc(&client, &mut initialized, init).await.unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        let list = json!({"jsonrpc":"2.0","method":"tools/list","id":2});
        let reply = rpc(&client, &mut initialized, list).await.unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), super::super::specs(true).len());
        assert!(tools.iter().all(|tool| tool.get("type").is_none()));
        let mut notification = request();
        notification.as_object_mut().unwrap().remove("id");
        assert!(rpc(&client, &mut initialized, notification).await.is_none());
        for (field, value) in [
            ("_meta", json!({})),
            ("_meta", json!(["call_42"])),
            ("_meta", json!({"callId":" "})),
            ("name", json!("unknown")),
            ("runId", json!("another-run")),
            ("root", json!("C:/")),
            ("arguments", json!({})),
            (
                "arguments",
                json!({"paths":["one.txt"],"permission":"full"}),
            ),
        ] {
            let mut bad = request();
            bad["params"][field] = value;
            let reply = rpc(&client, &mut initialized, bad).await.unwrap();
            assert_eq!(reply["error"]["code"], -32602);
        }
    }

    #[tokio::test]
    async fn authenticated_pipe_preserves_call_id_and_large_reply() {
        let client = client();
        let mut server = pipe(&client);
        let result = json!({"text":"x".repeat(150_000)});
        let mut initialized = true;
        let host = async {
            server.connect().await.unwrap();
            let call = receive(&mut server, client.secret).await.unwrap();
            assert_eq!(call.meta.call_id, "call_42");
            assert_eq!(call.arguments, request()["params"]["arguments"]);
            assert_eq!(
                serde_json::to_value(&call).unwrap()["_meta"],
                json!({"callId":"call_42"})
            );
            respond(&mut server, Ok(result.clone())).await.unwrap();
        };
        let reply = timeout(IO_TIMEOUT, async {
            let (_, reply) = tokio::join!(host, rpc(&client, &mut initialized, request()));
            reply.unwrap()
        })
        .await
        .unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["isError"], false);
        assert_eq!(reply["result"]["content"][0]["text"], result.to_string());
    }

    #[tokio::test]
    async fn rejects_bad_secret_before_reading_payload_and_bounds_frames() {
        let client = client();
        let mut server = pipe(&client);
        let mut peer = ClientOptions::new()
            .open(address(&client.id.to_string()))
            .unwrap();
        server.connect().await.unwrap();
        peer.write_all(Uuid::new_v4().as_bytes()).await.unwrap();
        let rejected = timeout(IO_TIMEOUT, receive(&mut server, client.secret))
            .await
            .unwrap();
        assert!(rejected.is_err());
        peer.write_u32(LIMIT as u32 + 1).await.unwrap();
        assert!(timeout(IO_TIMEOUT, read_frame(&mut server, LIMIT))
            .await
            .unwrap()
            .is_err());
    }
}
