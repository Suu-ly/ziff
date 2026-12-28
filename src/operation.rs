//! Keep one cancellation owner across loading, fetching and comparison, including Git's children.
use std::{
    io::{self, Read},
    os::unix::process::CommandExt,
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Operation {
    request: Option<Arc<Request>>,
    limit: Option<Instant>,
    progress: Option<async_channel::Sender<&'static str>>,
}

pub(crate) const FETCH_TIMEOUT: Duration = Duration::from_secs(300);
pub(crate) const COMPARISON_TIMEOUT: Duration = Duration::from_secs(45);

struct Request {
    owner: Weak<()>,
    deadline: Mutex<Deadline>,
    comparison_budget: Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Loading,
    SignIn,
    Fetch,
    Compare,
}

struct Deadline {
    expires: Option<Instant>,
    phase: Phase,
}

impl Deadline {
    fn new(phase: Phase, budget: Duration) -> Self {
        Self {
            expires: Instant::now().checked_add(budget),
            phase,
        }
    }

    fn timeout_message(&self) -> &'static str {
        match self.phase {
            Phase::Loading => {
                "Loading the review timed out after 15 seconds. Check your network and retry."
            }
            Phase::SignIn => "Sign-in timed out. Please try again.",
            Phase::Fetch => "Git fetch timed out after 5 minutes. Check your network and retry.",
            Phase::Compare => "Preparing the comparison timed out.",
        }
    }
}

impl Operation {
    pub(crate) fn new(owner: Weak<()>, budget: Duration) -> Self {
        Self::with_deadline(owner, Deadline::new(Phase::Loading, budget), Duration::MAX)
    }

    pub(crate) fn cli(owner: Weak<()>, api_budget: Option<Duration>) -> Self {
        let initial = match api_budget {
            Some(budget) => Deadline::new(Phase::Loading, budget),
            None => Deadline::new(Phase::Compare, COMPARISON_TIMEOUT),
        };
        Self::with_deadline(owner, initial, COMPARISON_TIMEOUT)
    }

    fn with_deadline(owner: Weak<()>, initial: Deadline, comparison_budget: Duration) -> Self {
        Self {
            request: Some(Arc::new(Request {
                owner,
                deadline: Mutex::new(initial),
                comparison_budget,
            })),
            ..Self::default()
        }
    }

    pub(crate) fn track(&mut self) -> async_channel::Receiver<&'static str> {
        let (send, receive) = async_channel::unbounded();
        self.progress = Some(send);
        receive
    }

    pub fn report(&self, message: &'static str) {
        if let Some(progress) = &self.progress {
            let _ = progress.try_send(message);
        }
    }

    // A delayed worker cannot revive an expired request. All remotes and
    // retries in the same phase share a single deadline.
    fn transition(&self, phase: Phase, budget: Duration) -> anyhow::Result<()> {
        if let Some(request) = &self.request {
            let mut deadline = request.deadline.lock().unwrap();
            anyhow::ensure!(request.owner.strong_count() > 0, "Cancelled");
            anyhow::ensure!(
                deadline.expires.is_none_or(|end| Instant::now() < end),
                "{}",
                deadline.timeout_message()
            );
            if deadline.phase != phase {
                *deadline = Deadline::new(phase, budget);
            }
        }
        Ok(())
    }

    pub(crate) fn begin_fetch(&self) -> anyhow::Result<()> {
        self.transition(Phase::Fetch, FETCH_TIMEOUT)
    }

    pub(crate) fn begin_comparison(&self) -> anyhow::Result<()> {
        if let Some(request) = &self.request {
            self.transition(Phase::Compare, request.comparison_budget)?;
        }
        self.report("Preparing the diff…");
        Ok(())
    }

    pub(crate) fn timeout_message(&self) -> &'static str {
        self.request.as_ref().map_or("Operation timed out.", |r| {
            r.deadline.lock().unwrap().timeout_message()
        })
    }

    pub fn limited(&self, duration: Duration) -> Self {
        let until = Instant::now() + duration;
        Self {
            limit: Some(self.limit.map_or(until, |old| old.min(until))),
            ..self.clone()
        }
    }

    pub fn remaining(&self) -> Duration {
        let deadline = self
            .request
            .as_ref()
            .and_then(|r| r.deadline.lock().unwrap().expires);
        deadline
            .into_iter()
            .chain(self.limit)
            .min()
            .map_or(Duration::MAX, |at| {
                at.saturating_duration_since(Instant::now())
            })
    }

    pub fn signing_in(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|r| r.deadline.lock().unwrap().phase == Phase::SignIn)
    }

    pub fn current(&self) -> bool {
        self.request
            .as_ref()
            .is_none_or(|r| r.owner.strong_count() > 0)
            && !self.remaining().is_zero()
    }

    // The browser has its own deadline. Restore exactly the unused network
    // budget afterwards, even if sign-in failed.
    pub fn during_sign_in<T>(&self, allowance: Duration, sign_in: impl FnOnce() -> T) -> T {
        let Some(request) = &self.request else {
            return sign_in();
        };
        let left = self.remaining();
        *request.deadline.lock().unwrap() = Deadline::new(Phase::SignIn, allowance);
        self.report("Waiting for sign-in…");
        let result = sign_in();
        *request.deadline.lock().unwrap() = Deadline::new(Phase::Loading, left);
        result
    }

    pub fn output(&self, command: &mut Command) -> io::Result<Output> {
        self.output_with_stdin(command, Stdio::null())
    }

    pub(crate) fn output_with_stdin(
        &self,
        command: &mut Command,
        stdin: Stdio,
    ) -> io::Result<Output> {
        command.stdin(stdin);
        if self.request.is_none() && self.limit.is_none() {
            return command.output();
        }
        if !self.current() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut child = command
            .process_group(0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        thread::scope(|scope| {
            // Drain both pipes during execution so large diffs cannot block the child.
            let stdout = scope.spawn(|| read_pipe(stdout));
            let stderr = scope.spawn(|| read_pipe(stderr));
            loop {
                // A child may exit while a grandchild still holds a pipe.
                // Keep the process group available for cancellation until EOF.
                if stdout.is_finished()
                    && stderr.is_finished()
                    && let Some(status) = child.try_wait()?
                {
                    return Ok(Output {
                        status,
                        stdout: stdout.join().unwrap()?,
                        stderr: stderr.join().unwrap()?,
                    });
                }
                if !self.current() {
                    // Only this command's new process group, including ssh or the auth runtime.
                    let _ = Command::new("/bin/kill")
                        .args(["-KILL", &format!("-{}", child.id())])
                        .status();
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::ErrorKind::TimedOut.into());
                }
                thread::sleep(Duration::from_millis(4));
            }
        })
    }
}

fn read_pipe(mut pipe: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_gets_one_budget_across_batches_and_cannot_revive_an_expired_request() {
        let owner = Arc::new(());
        for op in [
            Operation::new(Arc::downgrade(&owner), Duration::from_secs(15)),
            Operation::cli(Arc::downgrade(&owner), Some(Duration::from_secs(15))),
            Operation::cli(Arc::downgrade(&owner), None),
        ] {
            let worker = op.clone();
            assert!(worker.remaining() <= COMPARISON_TIMEOUT);
            worker.begin_fetch().unwrap();
            let first = op.remaining();
            assert!(first <= FETCH_TIMEOUT && first > Duration::from_secs(299));
            // Simulate the observed 127-second transfer, then a retry.
            let deadline = &op.request.as_ref().unwrap().deadline;
            let after_transfer =
                deadline.lock().unwrap().expires.unwrap() - Duration::from_secs(127);
            deadline.lock().unwrap().expires = Some(after_transfer);
            op.begin_fetch().unwrap();
            assert!(worker.current());
            assert_eq!(deadline.lock().unwrap().expires, Some(after_transfer));
            op.request
                .as_ref()
                .unwrap()
                .deadline
                .lock()
                .unwrap()
                .expires = Some(Instant::now());
            assert!(worker.begin_fetch().is_err() && worker.begin_comparison().is_err());
            assert!(worker.timeout_message().contains("Git fetch"));
        }
        let expired = Operation::new(Arc::downgrade(&owner), Duration::ZERO);
        assert!(expired.begin_fetch().is_err());
        assert!(expired.timeout_message().contains("15 seconds"));
    }

    #[test]
    fn cancellation_stops_a_fetch_and_descendants_holding_its_pipes() {
        let owner = Arc::new(());
        let request = Operation::new(Arc::downgrade(&owner), Duration::from_secs(15));
        request.begin_fetch().unwrap();
        let dir = tempfile::tempdir().unwrap();
        thread::scope(|scope| {
            let child = scope.spawn(|| {
                request.output(
                    Command::new("/bin/sh")
                        .current_dir(dir.path())
                        .args(["-c", "sleep 10 & echo ready > started; wait"]),
                )
            });
            let start = Instant::now();
            while !dir.path().join("started").exists() {
                assert!(start.elapsed() < Duration::from_secs(4));
                thread::sleep(Duration::from_millis(5));
            }
            drop(owner);
            assert_eq!(
                child.join().unwrap().unwrap_err().kind(),
                io::ErrorKind::TimedOut
            );
            assert!(start.elapsed() < Duration::from_secs(5));
        });
    }

    #[test]
    fn optional_lookup_can_expire_without_cancelling_the_request() {
        let owner = Arc::new(());
        let request = Operation::new(Arc::downgrade(&owner), Duration::from_secs(5));
        let lookup = request.limited(Duration::from_millis(50));
        let error = lookup
            .output(Command::new("/bin/sh").args(["-c", "sleep 10; echo late"]))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(request.current());
        drop(owner);
        assert!(!request.current());
    }

    #[test]
    fn authentication_has_a_separate_budget() {
        let owner = Arc::new(());
        let request = Operation::new(Arc::downgrade(&owner), Duration::from_secs(15));
        let initial = request.remaining();
        request.during_sign_in(Duration::from_secs(180), || {
            assert!(request.signing_in());
            assert!(request.remaining() > Duration::from_secs(175));
        });
        assert!(!request.signing_in());
        assert!(request.remaining() <= initial);
        assert!(request.remaining() > Duration::from_secs(14));
    }
}
