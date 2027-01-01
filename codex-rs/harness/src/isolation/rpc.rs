//! Single-session, sequential client for the pinned Exec Server stdio protocol.
use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::process::Child;
use tokio::process::ChildStdin;
use tokio::process::ChildStdout;
use tokio::process::Command;
use tokio::time::timeout;

// Fork protocol revision stamped into the trusted image at build time.
const PROTOCOL_COMMIT: &str = "b346607479bca544fcb9d7d7954c8463e45a4a61";
const WORKSPACE: &str = "file:///workspace";
const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_PAYLOAD: usize = 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);

pub(super) struct Rpc {
    pub(super) session: String,
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    exit_events: HashMap<String, (u64, i32)>,
    next_id: u64,
    ready: bool,
}

#[derive(Debug)]
pub struct Output {
    pub data: Vec<u8>,
    /// Pass this value unchanged as the next read's `after` argument.
    pub next_seq: Option<u64>,
    /// True once the process and its streams have closed and all pages were read.
    pub exited: bool,
    pub exit_code: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadResponse {
    chunks: Vec<Chunk>,
    next_seq: u64,
    exited: bool,
    closed: bool,
    exit_code: Option<i32>,
    failure: Option<String>,
}

#[derive(Deserialize)]
struct Chunk {
    seq: u64,
    chunk: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExitEvent {
    process_id: String,
    seq: u64,
    exit_code: i32,
}

fn workspace_uri(path: &str) -> Result<String> {
    ensure!(
        path.len() <= 4096
            && path.split('/').all(|part| {
                !matches!(part, "" | "." | ".." | ".git")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }),
        "expected a relative workspace path"
    );
    Ok(format!("{WORKSPACE}/{path}"))
}

impl Rpc {
    pub(super) async fn connect(mut command: Command) -> Result<Self> {
        let mut child = command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut rpc = Self {
            input: child.stdin.take().context("missing executor stdin")?,
            output: BufReader::new(child.stdout.take().context("missing executor stdout")?),
            exit_events: HashMap::new(),
            child,
            next_id: 1,
            session: String::new(),
            ready: true,
        };
        let hello = rpc
            .call("initialize", json!({"clientName":"codex-harness"}))
            .await?;
        let info = &hello["environmentInfo"];
        let provider = info["providerId"]
            .as_str()
            .context("missing executor identity")?;
        let compatible = ["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"]
            .iter()
            .any(|target| {
                codex_build_info::build_id(PROTOCOL_COMMIT, target).as_deref() == Some(provider)
            });
        ensure!(
            hello["sessionId"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
                && compatible
                && info["cwd"] == WORKSPACE
                && info["executorVersion"] == "0.0.0"
                && info["platformOs"] == "linux",
            "incompatible executor session"
        );
        timeout(
            DEADLINE,
            rpc.send(json!({"method":"initialized","params":{}})),
        )
        .await??;
        rpc.session = hello["sessionId"]
            .as_str()
            .context("missing session")?
            .into();
        Ok(rpc)
    }

    async fn send(&mut self, message: Value) -> Result<()> {
        let mut frame = serde_json::to_vec(&message)?;
        ensure!(frame.len() < MAX_FRAME, "executor request too large");
        frame.push(b'\n');
        self.input.write_all(&frame).await?;
        self.input.flush().await?;
        Ok(())
    }

    async fn exchange(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        let mut frame = Vec::new();
        loop {
            frame.clear();
            (&mut self.output)
                .take(MAX_FRAME as u64)
                .read_until(b'\n', &mut frame)
                .await?;
            ensure!(
                frame.last() == Some(&b'\n'),
                "truncated or oversized executor response"
            );
            let mut message: Value = serde_json::from_slice(&frame)?;
            // process/read replays chunks, but only notifications identify the
            // sequence number of an exit interleaved with output.
            if message.get("id").is_none() {
                match message["method"].as_str() {
                    Some("process/exited") => {
                        let event: ExitEvent = serde_json::from_value(message["params"].take())?;
                        self.exit_events
                            .insert(event.process_id, (event.seq, event.exit_code));
                    }
                    Some("process/output" | "process/closed") => {}
                    _ => bail!("unexpected executor notification"),
                }
                continue;
            }
            ensure!(
                message["id"] == id && message.get("method").is_none(),
                "unexpected executor response"
            );
            if message.get("error").is_some() {
                ensure!(
                    message.get("result").is_none() && message["error"]["code"].is_i64(),
                    "invalid executor error"
                );
                self.ready = true;
                bail!("executor rejected {method}");
            }
            ensure!(message["result"].is_object(), "invalid executor result");
            return Ok(message["result"].take());
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        ensure!(self.ready, "executor disconnected");
        // Even task cancellation leaves this channel unusable until explicitly cleaned up.
        self.ready = false;
        let id = self.next_id;
        self.next_id += 1;
        let result = timeout(DEADLINE, self.exchange(id, method, params)).await??;
        self.ready = true;
        Ok(result)
    }

    pub(super) async fn start(&mut self, process: &str, argv: &[String]) -> Result<()> {
        ensure!(
            argv.first().is_some_and(|s| !s.is_empty())
                && argv.len() <= 4096
                && argv.iter().map(String::len).sum::<usize>() <= 128 * 1024
                && !argv.iter().any(|arg| arg.contains('\0')),
            "invalid process argv"
        );
        self.exit_events.remove(process);
        let result = self
            .call(
                "process/start",
                json!({
                    "processId":process,"argv":argv,"cwd":WORKSPACE,
                    "env":{"PATH":"/usr/local/bin:/usr/bin:/bin","HOME":"/tmp","TMPDIR":"/tmp"},
                    "tty":false,"pipeStdin":true,"arg0":null
                }),
            )
            .await?;
        ensure!(result["processId"] == process, "unexpected process id");
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn write_stdin(&mut self, process: &str, chunk: &[u8]) -> Result<()> {
        ensure!(chunk.len() <= MAX_PAYLOAD, "stdin chunk too large");
        let response = self.call("process/write", json!({
            "processId": process, "chunk": STANDARD.encode(chunk), "writeId": self.next_id.to_string()
        })).await?;
        ensure!(response["status"] == "accepted", "executor rejected stdin");
        Ok(())
    }

    pub(super) async fn read(&mut self, process: &str, after: Option<u64>) -> Result<Output> {
        let response = self
            .call(
                "process/read",
                json!({
                    "processId": process, "afterSeq":after, "maxBytes":65536, "waitMs":250
                }),
            )
            .await?;
        let page: ReadResponse = serde_json::from_value(response)?;
        ensure!(
            page.failure.is_none()
                && (!page.closed || page.exited)
                && page.exited == page.exit_code.is_some(),
            "invalid process state"
        );
        let mut data = Vec::new();
        let mut cursor = after.unwrap_or_default();
        let empty = page.chunks.is_empty();
        let exited = page.closed && empty;
        for chunk in page.chunks {
            ensure!(
                chunk.seq > cursor && chunk.seq < page.next_seq,
                "invalid output sequence"
            );
            // Closed is always last. Exit can precede late output, but exited
            // alone cannot distinguish that ordering from an evicted chunk.
            ensure!(
                chunk.seq - cursor == 1
                    || (chunk.seq - cursor == 2
                        && page.exit_code.is_some_and(|code| {
                            self.exit_events.get(process) == Some(&(cursor + 1, code))
                        })),
                "executor output no longer retained"
            );
            STANDARD.decode_vec(chunk.chunk, &mut data)?;
            cursor = chunk.seq;
        }
        // nextSeq points past the page. afterSeq identifies the last consumed
        // event. A closed process can still have multiple pages.
        let trailing = if empty {
            u64::from(page.exited) + u64::from(page.closed)
        } else {
            0
        };
        ensure!(
            page.next_seq > cursor && page.next_seq - cursor <= 1 + trailing,
            "invalid output cursor"
        );
        if exited {
            self.exit_events.remove(process);
        }
        Ok(Output {
            data,
            next_seq: page.next_seq.checked_sub(1),
            exited,
            exit_code: page.exit_code,
        })
    }

    #[cfg(test)]
    pub(super) async fn terminate(&mut self, process: &str) -> Result<()> {
        let result = self
            .call("process/terminate", json!({"processId":process}))
            .await?;
        ensure!(
            result["running"].is_boolean(),
            "invalid termination response"
        );
        Ok(())
    }

    pub(super) async fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        let result = self
            .call(
                "fs/readFile",
                json!({
                    "path":workspace_uri(path)?, "followSymlinks":false
                }),
            )
            .await?;
        let data = STANDARD.decode(result["dataBase64"].as_str().context("missing file data")?)?;
        ensure!(data.len() <= MAX_PAYLOAD, "file too large");
        Ok(data)
    }

    pub(super) async fn write_file(&mut self, path: &str, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= MAX_PAYLOAD, "file too large");
        self.call("fs/writeFile", json!({
            "path":workspace_uri(path)?, "followSymlinks":false, "dataBase64":STANDARD.encode(data)
        })).await?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) async fn lose_transport(&mut self) -> Result<()> {
        self.child.kill().await?;
        Ok(())
    }

    pub(super) async fn disconnect(&mut self) {
        self.ready = false;
        let _ = timeout(DEADLINE, self.child.kill()).await;
    }
}

#[cfg(all(test, unix))]
#[path = "rpc_tests.rs"]
mod tests;
