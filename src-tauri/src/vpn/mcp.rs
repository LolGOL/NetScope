use serde::Serialize;
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
    time::timeout,
};

const OFFERED_VERSION: &str = "2024-11-05";
const SUPPORTED_VERSIONS: [&str; 4] = [OFFERED_VERSION, "2025-03-26", "2025-06-18", "2025-11-25"];
const MAX_FRAME: usize = 1024 * 1024;
const MAX_MESSAGES: usize = 64;
const MAX_TOOL_PAGES: usize = 8;
const CALL_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Error {
    Spawn,
    Io,
    Closed,
    Timeout,
    Malformed,
    Schema,
    FrameLimit,
    Protocol,
    ToolMissing,
    Rejected,
}

impl Error {
    pub(super) fn fatal(self) -> bool {
        !matches!(self, Self::ToolMissing | Self::Rejected | Self::Schema)
    }
}

// An exhaustive wire allowlist. The caller cannot supply a tool, action, or arguments.
#[derive(Clone, Copy)]
pub(super) enum Read {
    Status,
    Traffic,
    Connections,
    Dns,
    Settings,
}

impl Read {
    fn params(self) -> (&'static str, Value) {
        match self {
            Self::Status => ("vpn_status", json!({"action": "status"})),
            Self::Traffic => ("diagnostics_run", json!({"action": "traffic"})),
            Self::Connections => (
                "diagnostics_run",
                json!({"action": "connection_log", "filter": "all"}),
            ),
            Self::Dns => (
                "diagnostics_run",
                json!({"action": "connection_log", "filter": "dns"}),
            ),
            Self::Settings => ("settings_get", json!({"action": "all"})),
        }
    }
}

pub(super) struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: JoinHandle<()>,
    id: u64,
    limit: Duration,
    allowed_tools: [bool; 3],
    pub(super) version: &'static str,
}

impl Mcp {
    pub(super) async fn start(path: &Path) -> Result<Self, Error> {
        let mut command = Command::new(path);
        command.arg("mcp");
        let mut client = Self::spawn(command, CALL_LIMIT)?;
        if let Err(error) = client.initialize().await {
            client.close().await;
            return Err(error);
        }
        Ok(client)
    }

    pub(super) fn spawn(mut command: Command, limit: Duration) -> Result<Self, Error> {
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Error::Spawn)?;
        let stdin = child.stdin.take().ok_or(Error::Spawn)?;
        let stdout = child.stdout.take().ok_or(Error::Spawn)?;
        let mut stderr = child.stderr.take().ok_or(Error::Spawn)?;
        // Drain in constant memory. Vendor messages may contain private details.
        let stderr = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        });
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            stderr,
            id: 0,
            limit,
            allowed_tools: [false; 3],
            version: OFFERED_VERSION,
        })
    }

    pub(super) async fn initialize(&mut self) -> Result<(), Error> {
        // Apply a single deadline to the entire handshake, including tool discovery.
        timeout(self.limit, self.handshake())
            .await
            .map_err(|_| Error::Timeout)?
    }

    async fn handshake(&mut self) -> Result<(), Error> {
        let result = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": OFFERED_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "NetScope", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await?;
        self.version = SUPPORTED_VERSIONS
            .into_iter()
            .find(|version| result["protocolVersion"].as_str() == Some(*version))
            .ok_or(Error::Protocol)?;
        if !result["capabilities"]["tools"].is_object() {
            return Err(Error::ToolMissing);
        }
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        let mut params = json!({});
        for _ in 0..MAX_TOOL_PAGES {
            let page = self.request("tools/list", params).await?;
            for tool in page["tools"].as_array().ok_or(Error::Malformed)? {
                if let Some(index) = tool["name"].as_str().and_then(tool_index) {
                    self.allowed_tools[index] = true;
                }
            }
            match page.get("nextCursor") {
                None | Some(Value::Null) => return Ok(()),
                Some(Value::String(cursor)) if !cursor.is_empty() && cursor.len() <= 2048 => {
                    params = json!({"cursor": cursor});
                }
                _ => return Err(Error::Malformed),
            }
        }
        Err(Error::FrameLimit)
    }

    pub(super) async fn read(&mut self, operation: Read) -> Result<Value, Error> {
        let (name, arguments) = operation.params();
        let index = tool_index(name).ok_or(Error::ToolMissing)?;
        if !self.allowed_tools[index] {
            return Err(Error::ToolMissing);
        }
        let response = timeout(
            self.limit,
            self.request("tools/call", json!({"name": name, "arguments": arguments})),
        )
        .await
        .map_err(|_| Error::Timeout)??;
        if response["isError"] == true {
            return Err(Error::Rejected);
        }
        if let Some(content) = response.get("structuredContent").filter(|v| v.is_object()) {
            return Ok(content.clone());
        }
        response["content"]
            .as_array()
            .and_then(|parts| {
                parts.iter().find_map(|item| {
                    (item["type"] == "text")
                        .then(|| item["text"].as_str())
                        .flatten()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .filter(Value::is_object)
                })
            })
            .ok_or(Error::Schema)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        self.id = self.id.checked_add(1).ok_or(Error::Protocol)?;
        let id = self.id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        for _ in 0..MAX_MESSAGES {
            let message = self.receive().await?;
            if message["jsonrpc"] != "2.0" {
                return Err(Error::Malformed);
            }
            if let Some(method) = message["method"].as_str() {
                if let Some(server_id) = message.get("id") {
                    let mut reply = json!({"jsonrpc": "2.0", "id": server_id});
                    if method == "ping" {
                        reply["result"] = json!({});
                    } else {
                        reply["error"] = json!({"code": -32601, "message": "Method not found"});
                    }
                    self.send(&reply).await?;
                }
                continue;
            }
            if message["id"].as_u64() != Some(id) {
                continue;
            }
            return match (message.get("result"), message.get("error")) {
                (Some(result), None) if result.is_object() => Ok(result.clone()),
                (None, Some(error)) if error["code"].as_i64().is_some() => Err(Error::Rejected),
                _ => Err(Error::Malformed),
            };
        }
        Err(Error::FrameLimit)
    }

    async fn send(&mut self, message: &Value) -> Result<(), Error> {
        let mut data = serde_json::to_vec(message).map_err(|_| Error::Malformed)?;
        if data.len() >= MAX_FRAME {
            return Err(Error::FrameLimit);
        }
        data.push(b'\n');
        let stdin = self.stdin.as_mut().ok_or(Error::Closed)?;
        stdin.write_all(&data).await.map_err(|_| Error::Io)?;
        stdin.flush().await.map_err(|_| Error::Io)
    }

    async fn receive(&mut self) -> Result<Value, Error> {
        let mut frame = Vec::new();
        loop {
            let chunk = self.stdout.fill_buf().await.map_err(|_| Error::Io)?;
            if chunk.is_empty() {
                return Err(Error::Closed);
            }
            let newline = chunk.iter().position(|byte| *byte == b'\n');
            let count = newline.map_or(chunk.len(), |index| index + 1);
            if frame.len() + count > MAX_FRAME {
                return Err(Error::FrameLimit);
            }
            frame.extend_from_slice(&chunk[..count]);
            self.stdout.consume(count);
            if newline.is_some() {
                return serde_json::from_slice(&frame).map_err(|_| Error::Malformed);
            }
        }
    }

    pub(super) async fn close(&mut self) {
        drop(self.stdin.take());
        if !matches!(
            timeout(Duration::from_millis(250), self.child.wait()).await,
            Ok(Ok(_))
        ) {
            let _ = self.child.start_kill();
            let _ = timeout(Duration::from_millis(750), self.child.wait()).await;
        }
        self.stderr.abort();
    }
}

fn tool_index(name: &str) -> Option<usize> {
    ["vpn_status", "diagnostics_run", "settings_get"]
        .iter()
        .position(|tool| *tool == name)
}

#[cfg(test)]
#[test]
fn catalog_cannot_enable_mutating_or_active_operations() {
    for name in [
        "vpn_control",
        "settings_update",
        "routing_manage",
        "configs_manage",
        "profiles_manage",
        "backup_restore",
        "gaming_manage",
        "arbitrary_plugin",
    ] {
        assert_eq!(tool_index(name), None);
    }
    let operations = [
        Read::Status,
        Read::Traffic,
        Read::Connections,
        Read::Dns,
        Read::Settings,
    ];
    assert_eq!(
        operations.map(Read::params),
        [
            ("vpn_status", json!({"action":"status"})),
            ("diagnostics_run", json!({"action":"traffic"})),
            (
                "diagnostics_run",
                json!({"action":"connection_log","filter":"all"})
            ),
            (
                "diagnostics_run",
                json!({"action":"connection_log","filter":"dns"})
            ),
            ("settings_get", json!({"action":"all"})),
        ]
    );
}
