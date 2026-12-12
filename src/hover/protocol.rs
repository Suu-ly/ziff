use super::Tools;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use url::Url;

pub(super) struct Client {
    process: Arc<Mutex<Child>>,
    input: Arc<Mutex<ChildStdin>>,
    messages: mpsc::Receiver<Value>,
    sequence: u64,
    #[cfg(test)]
    hover_requests: Arc<std::sync::atomic::AtomicUsize>,
}

impl Client {
    pub fn start(tools: &Tools, root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let uri = Url::from_directory_path(&root)
            .map_err(|_| anyhow::anyhow!("Invalid workspace path"))?;
        let mut process = Command::new(&tools.server)
            .args(["--lsp", "--stdio"])
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = Arc::new(Mutex::new(process.stdin.take().unwrap()));
        let writer = input.clone();
        let output = process.stdout.take().unwrap();
        let process = Arc::new(Mutex::new(process));
        tools.register(&process)?;
        let (tx, messages) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(output);
            while let Ok(message) = read_message(&mut reader) {
                if message.get("method").is_some() {
                    if message.get("id").is_some()
                        && write_message(&writer, client_reply(&message)).is_err()
                    {
                        break;
                    }
                    continue;
                }
                if tx.send(message).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            process,
            input,
            messages,
            sequence: 0,
            #[cfg(test)]
            hover_requests: tools.hover_requests.clone(),
        };
        let result = client.request("initialize", json!({
            "processId":std::process::id(),"rootUri":uri.as_str(),"workspaceFolders":[{"uri":uri.as_str(),"name":"Review"}],
            "capabilities":{"general":{"positionEncodings":["utf-16"]},"workspace":{"configuration":true},
                "textDocument":{"hover":{"contentFormat":["markdown","plaintext"]}}}
        }))?;
        ensure!(
            result["capabilities"]["hoverProvider"] != false
                && !result["capabilities"]["hoverProvider"].is_null(),
            "Server does not support hover"
        );
        client.notify("initialized", json!({}))?;
        Ok(client)
    }
    fn send(&mut self, message: Value) -> Result<()> {
        write_message(&self.input, message)
    }
    pub fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
    }
    pub fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        #[cfg(test)]
        if method == "textDocument/hover" {
            self.hover_requests
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.request_until(method, params, Duration::from_secs(30))
    }
    fn request_until(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.sequence += 1;
        let id = self.sequence;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let deadline = Instant::now() + timeout;
        loop {
            let msg = self
                .messages
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .context("tsgo stopped responding")?;
            if msg["id"] == id {
                if let Some(err) = msg.get("error") {
                    bail!("tsgo: {}", err["message"]);
                }
                return Ok(msg["result"].clone());
            }
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        if self
            .process
            .lock()
            .unwrap()
            .try_wait()
            .ok()
            .flatten()
            .is_some()
        {
            return;
        }
        if self
            .request_until("shutdown", Value::Null, Duration::from_millis(500))
            .is_ok()
        {
            let _ = self.notify("exit", Value::Null);
            let deadline = Instant::now() + Duration::from_millis(250);
            while Instant::now() < deadline {
                if self
                    .process
                    .lock()
                    .unwrap()
                    .try_wait()
                    .ok()
                    .flatten()
                    .is_some()
                {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = self.process.lock().unwrap().kill();
        let _ = self.process.lock().unwrap().wait();
    }
}
fn write_message(input: &Mutex<ChildStdin>, message: Value) -> Result<()> {
    let body = serde_json::to_vec(&message)?;
    let mut input = input.lock().unwrap();
    write!(input, "Content-Length: {}\r\n\r\n", body.len())?;
    input.write_all(&body)?;
    Ok(input.flush()?)
}

fn client_reply(msg: &Value) -> Value {
    let mut reply = match msg["method"].as_str() {
        Some("workspace/configuration") => {
            let count = msg["params"]["items"].as_array().map_or(0, Vec::len);
            let values = vec![Value::Null; count];
            json!({"result":values})
        }
        Some(
            "client/registerCapability"
            | "client/unregisterCapability"
            | "window/workDoneProgress/create",
        ) => json!({"result":null}),
        _ => json!({"error":{"code":-32601,"message":"Unsupported client method"}}),
    };
    reply["id"] = msg["id"].clone();
    reply["jsonrpc"] = json!("2.0");
    reply
}

fn read_message(reader: &mut impl BufRead) -> Result<Value> {
    let mut length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        ensure!(reader.read_line(&mut line)? > 0, "Closed server pipe");
        if line.trim_end().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("Content-Length")
        {
            length = Some(value.trim().parse()?);
        }
    }
    let length = length.context("Missing Content-Length")?;
    ensure!(
        length <= 32 * 1024 * 1024,
        "Oversized language server response"
    );
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}
