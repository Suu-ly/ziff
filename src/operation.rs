//! Bound all subprocesses in a review load to one deadline, including Git's children.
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
}

struct Request {
    owner: Weak<()>,
    deadline: Mutex<Deadline>,
}

struct Deadline {
    expires: Instant,
    signing_in: bool,
}

impl Operation {
    pub(crate) fn new(owner: Weak<()>, budget: Duration) -> Self {
        Self {
            request: Some(Arc::new(Request {
                owner,
                deadline: Mutex::new(Deadline {
                    expires: Instant::now() + budget,
                    signing_in: false,
                }),
            })),
            limit: None,
        }
    }

    pub fn limited(&self, duration: Duration) -> Self {
        let until = Instant::now() + duration;
        Self {
            request: self.request.clone(),
            limit: Some(self.limit.map_or(until, |old| old.min(until))),
        }
    }

    pub fn remaining(&self) -> Duration {
        let deadline = self
            .request
            .as_ref()
            .map(|r| r.deadline.lock().unwrap().expires);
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
            .is_some_and(|r| r.deadline.lock().unwrap().signing_in)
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
        *request.deadline.lock().unwrap() = Deadline {
            expires: Instant::now() + allowance,
            signing_in: true,
        };
        let result = sign_in();
        *request.deadline.lock().unwrap() = Deadline {
            expires: Instant::now() + left,
            signing_in: false,
        };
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
