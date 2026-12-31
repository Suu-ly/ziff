//! One bounded JSON request and one reply per local connection.
use super::*;
use anyhow::{Context, bail};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

pub(super) const MAX_MESSAGE: u64 = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(240);

fn reply_timeout(loads_review: bool) -> Duration {
    if loads_review {
        // Allow sign-in, API calls, the full fetch and comparison, plus dispatch.
        TIMEOUT + crate::operation::FETCH_TIMEOUT + crate::operation::COMPARISON_TIMEOUT
    } else {
        TIMEOUT
    }
}

fn socket_path(profile: &str) -> Result<PathBuf> {
    ensure!(
        profile
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
        "Invalid Ziff profile"
    );
    let directory = crate::store::support().join("cli");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)?;
    let meta = directory.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "Expected a private CLI directory"
    );
    Ok(directory.join(format!("{profile}.sock")))
}

fn read<T: serde::de::DeserializeOwned>(stream: &UnixStream) -> Result<T> {
    let mut bytes = Vec::new();
    stream.take(MAX_MESSAGE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_MESSAGE,
        "Ziff request or reply too large"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn write(stream: &UnixStream, value: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    ensure!(
        data.len() as u64 <= MAX_MESSAGE,
        "Ziff request or reply too large"
    );
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    (&*stream).write_all(&data)?;
    stream.shutdown(Shutdown::Write)?;
    Ok(())
}

fn start_app() -> Result<()> {
    let executable = std::env::current_exe()?;
    if let Some(app) = executable
        .ancestors()
        .nth(3)
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
    {
        ensure!(
            Command::new("/usr/bin/open")
                .arg(app)
                .args(["--args", "--wait-for-cli"])
                .status()?
                .success(),
            "Could not open Ziff"
        );
    } else {
        use std::process::Stdio;
        Command::new(executable)
            .arg("--wait-for-cli")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
    }
    Ok(())
}

fn connect(path: &Path, launch: bool) -> Result<UnixStream> {
    let start = Instant::now();
    let mut launched = false;
    loop {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
                ensure!(launch, "No running Ziff review. Open a comparison first.");
                ensure!(
                    start.elapsed() < Duration::from_secs(15),
                    "Ziff did not start the CLI service. Check the installed edition and launcher."
                );
                if !launched {
                    start_app()?;
                    launched = true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

pub(super) fn send(request: &Invocation, launch: bool) -> Result<Value> {
    let stream = connect(&socket_path(&request.profile)?, launch)?;
    stream.set_read_timeout(Some(reply_timeout(launch)))?;
    write(&stream, request)?;
    read(&stream).context("Could not confirm command result")
}

fn handle(
    stream: &UnixStream,
    registry: &Registry,
    requests: &async_channel::Sender<Request>,
) -> Result<Value> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let request: Invocation = read(stream)?;
    ensure!(
        request.directory.is_absolute(),
        "Expected an absolute directory"
    );
    let intent = registry.resolve(&request)?;
    let timeout = reply_timeout(matches!(
        intent,
        Intent::OpenReview { .. } | Intent::Compare { .. } | Intent::Resume
    ));
    let (reply, result) = mpsc::channel();
    if requests
        .try_send(Request {
            directory: request.directory,
            intent,
            reply,
        })
        .is_err()
    {
        bail!("Ziff is busy or closing");
    }
    result
        .recv_timeout(timeout)
        .context("Ziff did not confirm the result")
}

pub(crate) fn listen(registry: Registry) -> Result<async_channel::Receiver<Request>> {
    let path = socket_path(registry.profile)?;
    // Only the lock holder can reclaim an abandoned socket after a crash.
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock()
        .context("Another Ziff instance owns the CLI socket")?;
    if path.exists() {
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("Ziff CLI".into())
        .spawn(move || {
            let _lock = lock;
            for stream in listener.incoming().flatten() {
                let response =
                    handle(&stream, &registry, &tx).unwrap_or_else(|e| error("request_failed", e));
                let _ = write(&stream, &response);
                if tx.is_closed() {
                    break;
                }
            }
        })?;
    Ok(rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_deadline_allows_login_and_a_full_fetch_only_for_loads() {
        let combined = Duration::from_secs(180 + 15 + 300 + 45);
        assert!(reply_timeout(true) > combined);
        assert_eq!(reply_timeout(false), Duration::from_secs(240));
    }

    #[test]
    fn socket_confirms_results_and_rejects_other_profiles_and_versions_before_dispatch() {
        let registry = Registry::new(None);
        let (tx, rx) = async_channel::bounded(1);
        let mut request = Invocation {
            version: VERSION,
            profile: "wrong".into(),
            directory: "/".into(),
            action: "status".into(),
            args: Arguments::new(),
        };
        let invoke = |request: &Invocation| {
            let (client, server) = UnixStream::pair().unwrap();
            write(&client, request).unwrap();
            handle(&server, &registry, &tx)
        };
        assert!(invoke(&request).is_err());
        request.profile = registry.profile.into();
        request.version += 1;
        assert!(invoke(&request).is_err());
        assert!(rx.is_empty());
        request.version = VERSION;
        let worker = std::thread::spawn(move || {
            let request = rx.recv_blocking().unwrap();
            assert!(matches!(request.intent, Intent::Status));
            request
                .reply
                .send(json!({"status":"ready","review":"mounted"}))
                .unwrap();
        });
        assert_eq!(invoke(&request).unwrap()["review"], "mounted");
        worker.join().unwrap();
    }
}
