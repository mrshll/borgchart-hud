//! Bounded direct child execution, adapted from borgchart's MIT-licensed
//! bounded_process.rs at 4c74722. Copyright (c) 2026 The borgchart authors.

use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};

pub enum Error {
    Spawn(io::ErrorKind),
    Io,
    Deadline,
    OutputLimit,
    Cancelled,
}

struct OwnedChild(Option<Child>);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let Some(child) = self.0.as_mut() else {
            return;
        };
        // End the whole group so descendants cannot keep its pipes open.
        if let Some(group) = Pid::from_raw(child.id() as i32) {
            let _ = kill_process_group(group, Signal::KILL);
        }
        let until = Instant::now() + Duration::from_millis(250);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

pub struct Limits {
    pub timeout: Duration,
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
}

pub fn run(cmd: &mut Command, limits: Limits, cancelled: &AtomicBool) -> Result<Output, Error> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let deadline = Instant::now() + limits.timeout;
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::Spawn(error.kind()))?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut owned = OwnedChild(Some(child));
    nonblocking(&stdout)?;
    nonblocking(&stderr)?;

    let mut out = Vec::new();
    let mut remaining_err = limits.stderr_bytes;
    let mut out_eof = false;
    let mut err_eof = false;
    let mut buffer = [0; 8192];
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Error::Deadline);
        }

        let before = (out.len(), remaining_err);
        if !out_eof && let Some(n) = read(&mut stdout, &mut buffer)? {
            out_eof = n == 0;
            if n > limits.stdout_bytes.saturating_sub(out.len()) {
                return Err(Error::OutputLimit);
            }
            out.extend_from_slice(&buffer[..n]);
        }
        if !err_eof && let Some(n) = read(&mut stderr, &mut buffer)? {
            err_eof = n == 0;
            remaining_err = remaining_err.checked_sub(n).ok_or(Error::OutputLimit)?;
        }

        // Keep the leader unreaped while the pipes are open, so a timeout
        // can safely kill its group even if the leader has already exited.
        if out_eof
            && err_eof
            && let Some(status) = owned
                .0
                .as_mut()
                .unwrap()
                .try_wait()
                .map_err(|_| Error::Io)?
        {
            owned.0 = None;
            return Ok(Output {
                status,
                stdout: out,
            });
        }
        if (out.len(), remaining_err) == before {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn nonblocking(fd: &impl AsFd) -> Result<(), Error> {
    let flags = fcntl_getfl(fd).map_err(|_| Error::Io)?;
    fcntl_setfl(fd, flags | OFlags::NONBLOCK).map_err(|_| Error::Io)
}

fn read(pipe: &mut impl Read, buffer: &mut [u8]) -> Result<Option<usize>, Error> {
    match pipe.read(buffer) {
        Ok(n) => Ok(Some(n)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) =>
        {
            Ok(None)
        }
        Err(_) => Err(Error::Io),
    }
}
