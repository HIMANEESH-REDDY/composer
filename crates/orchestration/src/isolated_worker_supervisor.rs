//! Bounded direct-child supervision for trusted Docker CLI processes.
//! Not a sandbox: descendants and inherited handles require OS-level containment.
use composer_core::MAX_CAPABILITY_FRAME_BYTES;
use std::{
    io::{self, Read, Write},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_STDERR: usize = 64 * 1024;
const MAX_INPUT: usize = MAX_CAPABILITY_FRAME_BYTES + 1;
const CLEANUP: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    InputLimit,
    Deadline,
    StdoutLimit,
    StderrLimit,
    Io,
    Cleanup,
}

enum Event {
    Input(io::Result<()>),
    Stdout(io::Result<Vec<u8>>),
    Stderr(io::Result<Vec<u8>>),
}

fn read_bounded(mut pipe: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.by_ref()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn reap(child: &mut Child) -> Result<(), Failure> {
    if child.try_wait().map_err(|_| Failure::Cleanup)?.is_some() {
        return Ok(());
    }
    let _ = child.kill();
    let start = Instant::now();
    loop {
        if child.try_wait().map_err(|_| Failure::Cleanup)?.is_some() {
            return Ok(());
        }
        if start.elapsed() >= CLEANUP {
            return Err(Failure::Cleanup);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// Only call for trusted direct-child command processes. Input,
/// output and error pipes are serviced concurrently; no unbounded wait_with_output.
/// Deadline covers pipe activity and direct-child exit after spawn.
pub fn run(command: &mut Command, input: &[u8], timeout: Duration) -> Result<Output, Failure> {
    if input.len() > MAX_INPUT {
        return Err(Failure::InputLimit);
    }
    if timeout.is_zero() {
        return Err(Failure::Deadline);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Failure::Io)?;
    let start = Instant::now();
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    let input = input.to_vec();
    let sender = tx.clone();
    let writer = thread::Builder::new().spawn(move || {
        let result = stdin.write_all(&input);
        drop(stdin);
        let _ = sender.send(Event::Input(result));
    });
    let sender = tx.clone();
    let reader = thread::Builder::new().spawn(move || {
        let _ = sender.send(Event::Stdout(read_bounded(
            stdout,
            MAX_CAPABILITY_FRAME_BYTES,
        )));
    });
    let errors = thread::Builder::new().spawn(move || {
        let _ = tx.send(Event::Stderr(read_bounded(stderr, MAX_STDERR)));
    });
    if writer.is_err() || reader.is_err() || errors.is_err() {
        reap(&mut child)?;
        return Err(Failure::Io);
    }
    let result = (|| {
        let (mut input, mut stdout, mut stderr, mut status) = (None, None, None, None);
        loop {
            if start.elapsed() >= timeout {
                return Err(Failure::Deadline);
            }
            while let Ok(event) = rx.try_recv() {
                match event {
                    Event::Input(result) => input = Some(result),
                    Event::Stdout(result) => {
                        let bytes = result.map_err(|_| Failure::Io)?;
                        if bytes.len() > MAX_CAPABILITY_FRAME_BYTES {
                            return Err(Failure::StdoutLimit);
                        }
                        stdout = Some(bytes);
                    }
                    Event::Stderr(result) => {
                        let bytes = result.map_err(|_| Failure::Io)?;
                        if bytes.len() > MAX_STDERR {
                            return Err(Failure::StderrLimit);
                        }
                        stderr = Some(bytes);
                    }
                }
            }
            if status.is_none() {
                status = child.try_wait().map_err(|_| Failure::Io)?;
            }
            if let (Some(input), Some(stdout), Some(stderr), Some(status)) =
                (input.as_ref(), stdout.as_mut(), stderr.as_mut(), status)
            {
                if let Err(error) = input {
                    // Early rejection can legitimately close its input pipe.
                    if status.success() || error.kind() != io::ErrorKind::BrokenPipe {
                        return Err(Failure::Io);
                    }
                }
                return Ok(Output {
                    status,
                    stdout: std::mem::take(stdout),
                    stderr: std::mem::take(stderr),
                });
            }
            thread::sleep(Duration::from_millis(5));
        }
    })();
    if result.is_err() {
        reap(&mut child)?;
    }
    // Do not join potentially blocked workers on a failure: inherited pipes
    // are not cancellable via std alone. Container lifecycle is separately checked by the adapter.
    result
}
