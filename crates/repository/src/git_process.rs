//! Deadline and bounded pipe capture for trusted Git CLI direct children.
//! Windows attaches trusted Git commands to a private job after spawn.
//! This does not eliminate the pre-assignment race or bound decompression memory.
use std::{
    io::{self, Read},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[path = "git_process_windows.rs"]
mod windows_job;

pub(crate) const MAX_STDOUT: usize = 8 * 1024 * 1024;
const MAX_STDERR: usize = 1024 * 1024;
const REAP_BUDGET: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(5);

fn capture(pipe: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    pipe.take((limit + 1) as u64).read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(io::Error::other("Git output exceeds capture budget"));
    }
    Ok(data)
}

fn reap(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    let _ = child.kill();
    let start = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        if start.elapsed() >= REAP_BUDGET {
            return Err(io::Error::other(
                "Git direct-child cleanup deadline exceeded",
            ));
        }
        thread::sleep(POLL);
    }
}

pub(crate) fn run(
    command: &mut Command,
    timeout: Duration,
    stdout_limit: usize,
) -> io::Result<Output> {
    if timeout.is_zero() || stdout_limit > MAX_STDOUT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Git process budget",
        ));
    }
    #[cfg(windows)]
    let job = windows_job::Job::new()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    #[cfg(windows)]
    if let Err(error) = job.attach(&child) {
        reap(&mut child)?;
        return Err(error);
    }
    let start = Instant::now();
    let result = (|| {
        let out = child.stdout.take().expect("piped stdout");
        let err = child.stderr.take().expect("piped stderr");
        let (tx, rx) = mpsc::channel();
        let sender = tx.clone();
        thread::Builder::new().spawn(move || {
            let _ = sender.send((true, capture(out, stdout_limit)));
        })?;
        thread::Builder::new().spawn(move || {
            let _ = tx.send((false, capture(err, MAX_STDERR)));
        })?;
        let (mut stdout, mut stderr, mut status) = (None, None, None);
        loop {
            if start.elapsed() >= timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Git direct-child deadline exceeded",
                ));
            }
            while let Ok((is_stdout, data)) = rx.try_recv() {
                if is_stdout {
                    stdout = Some(data?);
                } else {
                    stderr = Some(data?);
                }
            }
            if status.is_none() {
                status = child.try_wait()?;
            }
            if let (Some(status), Some(stdout), Some(stderr)) =
                (status, stdout.as_mut(), stderr.as_mut())
            {
                return Ok(Output {
                    status,
                    stdout: std::mem::take(stdout),
                    stderr: std::mem::take(stderr),
                });
            }
            thread::sleep(POLL);
        }
    })();
    // Even a successful root exit may leave descendants with closed pipes.
    // Terminate only our private job and verify that all members exited.
    #[cfg(windows)]
    let cleanup = job.terminate_and_wait(REAP_BUDGET);
    if result.is_err() {
        reap(&mut child)?;
    }
    #[cfg(windows)]
    cleanup?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // Invoke only this first-party test executable, never an acquired program.
    #[test]
    fn child_probe() {
        use std::io::Write;
        match std::env::var("COMPOSER_GIT_PROCESS_TEST").as_deref() {
            Ok("hang") => thread::sleep(Duration::from_secs(15)),
            #[cfg(windows)]
            Ok("descendant" | "descendant-root-exits" | "descendant-no-pipes") => {
                // A trusted fixture gives the parent time to attach the job.
                thread::sleep(Duration::from_millis(150));
                let mode = std::env::var("COMPOSER_GIT_PROCESS_TEST").unwrap();
                let path = std::env::var_os("COMPOSER_GIT_PROCESS_TEST_PID").unwrap();
                let mut command = probe("hang");
                if mode == "descendant-no-pipes" {
                    command.stdout(Stdio::null()).stderr(Stdio::null());
                }
                #[expect(
                    clippy::zombie_processes,
                    reason = "owned fixture deliberately delegates descendant cleanup to Windows job supervisor"
                )]
                let child = command.spawn().unwrap();
                std::fs::write(path, child.id().to_string()).unwrap();
                if mode == "descendant" {
                    thread::sleep(Duration::from_secs(15));
                }
                // Intentionally leave the owned descendant to the supervisor.
            }
            Ok("stdout") => io::stdout().write_all(&vec![b'x'; 8192]).unwrap(),
            Ok("stderr") => io::stderr().write_all(&vec![b'x'; MAX_STDERR + 1]).unwrap(),
            Ok("ok") => {
                println!("owned stdout");
                eprintln!("owned stderr");
            }
            _ => {}
        }
    }

    fn probe(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "git_process::tests::child_probe", "--nocapture"])
            .env("COMPOSER_GIT_PROCESS_TEST", mode);
        command
    }

    #[test]
    fn captures_both_pipes_and_normal_exit() {
        let result = run(&mut probe("ok"), Duration::from_secs(10), 4096).unwrap();
        assert!(result.status.success());
        assert!(String::from_utf8_lossy(&result.stdout).contains("owned stdout"));
        assert!(String::from_utf8_lossy(&result.stderr).contains("owned stderr"));
    }

    #[test]
    fn refuses_both_pipe_overflows() {
        for mode in ["stdout", "stderr"] {
            let err = run(&mut probe(mode), Duration::from_secs(10), 4096).unwrap_err();
            assert_eq!(err.to_string(), "Git output exceeds capture budget");
        }
    }

    #[test]
    #[cfg(windows)]
    fn windows_job_reaps_descendant_with_or_without_live_root_and_pipes() {
        for (index, mode) in ["descendant", "descendant-root-exits", "descendant-no-pipes"]
            .iter()
            .enumerate()
        {
            let path = std::env::temp_dir().join(format!(
                "composer-git-job-{}-{index}-{}.pid",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut command = probe(mode);
            command.env("COMPOSER_GIT_PROCESS_TEST_PID", &path);
            let started = Instant::now();
            let result = run(&mut command, Duration::from_secs(2), 4096);
            let pid: u32 = std::fs::read_to_string(&path).unwrap().parse().unwrap();
            std::fs::remove_file(path).unwrap();
            match result {
                Ok(output) => {
                    assert_eq!(*mode, "descendant-no-pipes");
                    assert!(output.status.success());
                    println!("{mode}: root and pipes completed");
                }
                Err(error) => {
                    // Windows may retain inherited standard handles even when
                    // the descendant redirects its own standard streams.
                    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
                    println!("{mode}: deadline reached");
                }
            }
            assert!(started.elapsed() < Duration::from_secs(6));
            assert!(
                windows_job::test_process_exited(pid).unwrap(),
                "{mode} left a live descendant"
            );
        }
    }

    #[test]
    fn stalled_direct_child_is_reaped_on_deadline() {
        let start = Instant::now();
        let err = run(&mut probe("hang"), Duration::from_millis(500), 4096).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
