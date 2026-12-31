use super::{LanguageAdapter, Tools, progress::ServerProgress};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

pub struct LspClient {
    process: Arc<Mutex<Child>>,
    input: Arc<Mutex<Option<ChildStdin>>>,
    shutdown: mpsc::Receiver<()>,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub diagnostics: bool,
    #[cfg(test)]
    hover_requests: Arc<std::sync::atomic::AtomicUsize>,
}

pub(super) struct Launch<'a> {
    pub tools: &'a Tools,
    pub root: &'a Path,
    pub stopped: &'a AtomicBool,
    pub progress: ServerProgress,
}

// IDs 1 and 0 are reserved for the initialize/shutdown handshake. All other
// replies go to the owning session, where they can complete in any order.
impl LspClient {
    pub(super) fn start(
        launch: Launch<'_>,
        deliver: impl Fn(Option<Value>) + Send + 'static,
    ) -> Result<Self> {
        let Launch {
            tools,
            root,
            stopped,
            progress,
        } = launch;
        progress.starting(tools.adapter);
        let uri = Url::from_directory_path(root)
            .map_err(|_| anyhow::anyhow!("Invalid workspace path"))?;
        let folders = json!([{"uri":uri.as_str(),"name":"Review"}]);
        let mut cmd = Command::new(&tools.server);
        tools.adapter.configure(&mut cmd)?;

        let stderr = if cfg!(test) && std::env::var_os("DIFFUSE_TEST_LSP_LOG").is_some() {
            Stdio::inherit()
        } else {
            Stdio::null()
        };
        let mut child = cmd
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .with_context(|| format!("Launch {}", tools.adapter.id()))?;
        let input = Arc::new(Mutex::new(child.stdin.take()));
        let writer = input.clone();
        let output = child.stdout.take().unwrap();
        let process = Arc::new(Mutex::new(child));
        tools.register(&process)?;
        let (ready_tx, ready) = mpsc::channel();
        let (exit_tx, shutdown) = mpsc::channel();
        let adapter = tools.adapter;
        let roots = folders.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(output);
            while let Ok(message) = read_message(&mut reader) {
                if let Some(method) = message.get("method") {
                    if method == "$/progress" && message.get("id").is_none() {
                        progress.update(&message["params"]);
                    } else if message.get("id").is_some()
                        && write_message(&writer, client_reply(&message, adapter, &roots)).is_err()
                    {
                        break;
                    }
                    continue;
                }
                match message["id"].as_u64() {
                    Some(1) => {
                        let _ = ready_tx.send(message);
                    }
                    Some(0) => {
                        let _ = exit_tx.send(());
                    }
                    Some(_) => deliver(Some(message)),
                    None => {}
                }
            }
            deliver(None);
        });
        let mut client = Self {
            process,
            input,
            shutdown,
            hover: false,
            definition: false,
            references: false,
            diagnostics: false,
            #[cfg(test)]
            hover_requests: tools.hover_requests.clone(),
        };
        let settings = adapter.settings();
        let mut document_caps = json!({
            "references": {},
            "hover": {"contentFormat":["markdown","plaintext"]},
            "definition": {"linkSupport":true},
        });
        if adapter == LanguageAdapter::TypeScript {
            document_caps["diagnostic"] = json!({"dynamicRegistration":false,"relatedDocumentSupport":false,"tagSupport":{"valueSet":[1,2]}});
        }
        client.send(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "processId":std::process::id(),"rootUri":uri.as_str(),"workspaceFolders":folders,
                "initializationOptions":settings,
                "capabilities":{"general":{"positionEncodings":["utf-16"]},
                    "window":{"workDoneProgress":true},
                    "workspace":{"configuration":true,"workspaceFolders":true},
                    "textDocument":document_caps}
            }}),
        )?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let response = loop {
            ensure!(!stopped.load(Ordering::Acquire), "Startup cancelled");
            match ready.recv_timeout(Duration::from_millis(50)) {
                Ok(response) => break response,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => continue,
                Err(error) => return Err(error).context("Language server did not initialize"),
            }
        };
        ensure!(
            response.get("error").is_none(),
            "Initialization failed: {}",
            response["error"]["message"]
        );
        let caps = &response["result"]["capabilities"];
        ensure!(
            caps["positionEncoding"]
                .as_str()
                .is_none_or(|s| s == "utf-16"),
            "Unsupported position encoding"
        );
        let supported = |key: &str| caps[key] == true || caps[key].is_object();
        client.hover = supported("hoverProvider");
        client.definition = supported("definitionProvider");
        client.references = supported("referencesProvider");
        client.diagnostics =
            adapter == LanguageAdapter::TypeScript && supported("diagnosticProvider");
        ensure!(
            client.hover || client.definition || client.references,
            "Server provides no supported symbol queries"
        );
        client.notify("initialized", json!({}))?;
        if matches!(adapter, LanguageAdapter::Go | LanguageAdapter::Rust) {
            client.notify(
                "workspace/didChangeConfiguration",
                json!({"settings":{(adapter.id()):settings}}),
            )?;
        }
        Ok(client)
    }
    fn send(&self, value: Value) -> Result<()> {
        write_message(&self.input, value)
    }
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
    }
    pub fn request(&self, id: u64, method: &str, params: Value) -> Result<()> {
        #[cfg(test)]
        if method == "textDocument/hover" {
            self.hover_requests
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
    }
}

impl Drop for LspClient {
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
            .send(json!({"jsonrpc":"2.0","id":0,"method":"shutdown"}))
            .is_ok()
            && self
                .shutdown
                .recv_timeout(Duration::from_millis(500))
                .is_ok()
        {
            let _ = self.send(json!({"jsonrpc":"2.0","method":"exit"}));
        }
        self.input.lock().unwrap().take();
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
        let mut child = self.process.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn write_message(input: &Mutex<Option<ChildStdin>>, message: Value) -> Result<()> {
    let body = serde_json::to_vec(&message)?;
    let mut guard = input.lock().unwrap();
    let input = guard.as_mut().context("Server input closed")?;
    write!(input, "Content-Length: {}\r\n\r\n", body.len())?;
    input.write_all(&body)?;
    Ok(input.flush()?)
}

fn client_reply(msg: &Value, adapter: LanguageAdapter, folders: &Value) -> Value {
    let mut reply = match msg["method"].as_str() {
        Some("workspace/configuration") => {
            let settings = adapter.settings();
            let values = msg["params"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    let section = item["section"].as_str().unwrap_or_default();
                    if section.is_empty() {
                        return json!({(adapter.id()):settings});
                    }
                    let mut path = section.split('.');
                    if path.next() != Some(adapter.id()) {
                        return Value::Null;
                    }
                    path.fold(&settings, |v, part| &v[part]).clone()
                })
                .collect::<Vec<_>>();
            json!({"result":values})
        }
        Some("workspace/workspaceFolders") => json!({"result":folders}),
        Some(
            "window/workDoneProgress/create"
            | "workspace/diagnostic/refresh"
            | "workspace/semanticTokens/refresh"
            | "window/showMessageRequest",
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
