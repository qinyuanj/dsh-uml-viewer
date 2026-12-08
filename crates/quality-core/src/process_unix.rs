use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::{FromRawFd, IntoRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use super::{Ended, Program};

pub fn run(program: &Program, cwd: &Path) -> io::Result<i32> {
    let out = execute(program, cwd, false)?;
    Ok(status_code(out.status))
}

pub fn output(program: &Program, cwd: &Path) -> io::Result<Output> {
    execute(program, cwd, true)
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn npm_argv(args: &[&str]) -> Vec<String> {
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(
        which("npm")
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "npm".to_string()),
    );
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    argv
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
}

fn status_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| status.signal().map_or(1, |sig| 128 + sig))
}

fn resolve(name: &str, cwd: &Path) -> PathBuf {
    let path = Path::new(name);
    if path
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty())
    {
        cwd.join(path)
    } else {
        which(name).unwrap_or_else(|| path.to_path_buf())
    }
}

#[allow(clippy::disallowed_methods)]
fn build_command(
    program: &Program,
    cwd: &Path,
    environment: &[(OsString, OsString)],
    removed: &[OsString],
) -> io::Result<Command> {
    let mut cmd = match program {
        Program::Shell(text) => {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", text]);
            cmd
        }
        Program::Argv(argv) => {
            let (first, rest) = argv
                .split_first()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty argv"))?;
            let resolved = resolve(first, cwd);
            let mut cmd = Command::new(resolved);
            cmd.args(rest);
            cmd
        }
    };
    cmd.current_dir(cwd);
    for key in removed {
        cmd.env_remove(key);
    }
    for (key, value) in environment {
        cmd.env(key, value);
    }
    // Place the child in its own process group so kill(-pgid, SIGKILL) terminates
    // the entire process tree that remains in this group.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

fn kill_process_group(pgid: i32) {
    if pgid > 0 {
        unsafe {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

fn drain_timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the process group did not terminate within 10 seconds",
    )
}

fn wait_with_limit(child: &mut Child, limit: Duration) -> io::Result<Option<ExitStatus>> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() >= limit {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub struct Supervised {
    child: Child,
    pgid: i32,
    drained: bool,
}

impl Supervised {
    fn finish(&mut self) -> io::Result<()> {
        if self.drained {
            return Ok(());
        }
        kill_process_group(self.pgid);
        match wait_with_limit(&mut self.child, Duration::from_secs(10))? {
            Some(_) => {
                self.drained = true;
                Ok(())
            }
            None => Err(drain_timeout()),
        }
    }
}

impl Drop for Supervised {
    fn drop(&mut self) {
        if !self.drained {
            kill_process_group(self.pgid);
            let _ = self.child.wait();
        }
    }
}

pub fn start_supervised(
    program: &Program,
    cwd: &Path,
    environment: &[(OsString, OsString)],
    output: &File,
) -> io::Result<Supervised> {
    start_supervised_with_env_removals(program, cwd, environment, &[], output)
}

pub fn start_supervised_with_env_removals(
    program: &Program,
    cwd: &Path,
    environment: &[(OsString, OsString)],
    removed: &[OsString],
    output: &File,
) -> io::Result<Supervised> {
    let mut cmd = build_command(program, cwd, environment, removed)?;
    let stdout = output.try_clone()?;
    let stderr = output.try_clone()?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let child = cmd.spawn()?;
    let pgid = child.id() as i32;
    Ok(Supervised {
        child,
        pgid,
        drained: false,
    })
}

pub fn supervise(
    mut running: Supervised,
    timeout: Option<Duration>,
    stop: impl Fn() -> bool,
) -> io::Result<Ended> {
    let start = Instant::now();
    let ended = loop {
        if let Some(status) = running.child.try_wait()? {
            running.drained = false;
            break Ended::Exited(status_code(status));
        }
        if stop() {
            running.finish()?;
            break Ended::Stopped;
        }
        if timeout.is_some_and(|limit| start.elapsed() >= limit) {
            running.finish()?;
            break Ended::Timeout;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    // Ensure any surviving descendants in the process group are killed even
    // when the leader exited normally.
    kill_process_group(running.pgid);
    if !running.drained {
        let _ = running.child.try_wait();
        running.drained = true;
    }
    Ok(ended)
}

pub struct PipedSupervised {
    stdin: Option<File>,
    stdout: Option<File>,
    child: Child,
    pgid: i32,
    exit_code: Option<i32>,
    drained: bool,
}

impl PipedSupervised {
    pub fn take_stdin(&mut self) -> Option<File> {
        self.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<File> {
        self.stdout.take()
    }

    pub fn kill_and_drain(&mut self) -> io::Result<()> {
        self.stdin.take();
        kill_process_group(self.pgid);
        if self.exit_code.is_some() {
            self.drained = true;
            return Ok(());
        }
        match wait_with_limit(&mut self.child, Duration::from_secs(10))? {
            Some(status) => {
                self.exit_code = Some(status_code(status));
                self.drained = true;
                Ok(())
            }
            None => Err(drain_timeout()),
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.wait_exit_code(Duration::ZERO)
    }

    pub fn wait_exit_code(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        if let Some(code) = self.exit_code {
            return Ok(Some(code));
        }
        let status = if timeout.is_zero() {
            self.child.try_wait()?
        } else {
            wait_with_limit(&mut self.child, timeout)?
        };
        if let Some(status) = status {
            let code = status_code(status);
            self.exit_code = Some(code);
            self.drained = true;
            return Ok(Some(code));
        }
        Ok(None)
    }
}

impl Drop for PipedSupervised {
    fn drop(&mut self) {
        self.stdin.take();
        if !self.drained {
            kill_process_group(self.pgid);
            let _ = self.child.wait();
        }
    }
}

pub fn start_piped_supervised_with_env_removals(
    program: &Program,
    cwd: &Path,
    added: &[(OsString, OsString)],
    removed: &[OsString],
    stderr: &File,
) -> io::Result<PipedSupervised> {
    let mut cmd = build_command(program, cwd, added, removed)?;
    let child_stderr = stderr.try_clone()?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(child_stderr));
    let mut child = cmd.spawn()?;
    let pgid = child.id() as i32;
    let stdin = child
        .stdin
        .take()
        .map(|s| unsafe { File::from_raw_fd(s.into_raw_fd()) });
    let stdout = child
        .stdout
        .take()
        .map(|s| unsafe { File::from_raw_fd(s.into_raw_fd()) });
    Ok(PipedSupervised {
        stdin,
        stdout,
        child,
        pgid,
        exit_code: None,
        drained: false,
    })
}

fn reader<R: Read + Send + 'static>(
    stream: Option<R>,
) -> Option<std::thread::JoinHandle<io::Result<Vec<u8>>>> {
    stream.map(|mut stream| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    })
}

fn finish(reader: Option<std::thread::JoinHandle<io::Result<Vec<u8>>>>) -> io::Result<Vec<u8>> {
    match reader {
        None => Ok(Vec::new()),
        Some(reader) => reader
            .join()
            .map_err(|_| io::Error::other("process output reader panicked"))?,
    }
}

fn execute(program: &Program, cwd: &Path, capture: bool) -> io::Result<Output> {
    let mut cmd = build_command(program, cwd, &[], &[])?;
    if capture {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    } else {
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
    }
    let mut child = cmd.spawn()?;
    let pgid = child.id() as i32;
    let out = reader(child.stdout.take());
    let err = reader(child.stderr.take());
    let status = child.wait()?;
    kill_process_group(pgid);
    let stdout = finish(out)?;
    let stderr = finish(err)?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod piped_tests {
    use super::*;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn piped_supervised_streams_stdin_stdout_and_reports_exit_code() {
        let dir = std::env::temp_dir();
        let err_path = dir.join(format!("qc-piped-err-{}.log", std::process::id()));
        let stderr = File::create(&err_path).unwrap();
        let mut child = start_piped_supervised_with_env_removals(
            &Program::Shell("cat; exit 7"),
            &dir,
            &[],
            &[],
            &stderr,
        )
        .unwrap();
        let mut stdin = child.take_stdin().unwrap();
        let stdout = child.take_stdout().unwrap();
        writeln!(stdin, "hello-pipe").unwrap();
        stdin.flush().unwrap();
        drop(stdin);
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "hello-pipe", "unexpected line: {line:?}");
        assert_eq!(
            child.wait_exit_code(Duration::from_secs(5)).unwrap(),
            Some(7)
        );
        drop(stderr);
        let _ = fs::remove_file(&err_path);
    }

    #[test]
    fn piped_supervised_kill_and_drain_terminates_hanging_job() {
        let dir = std::env::temp_dir();
        let err_path = dir.join(format!("qc-piped-hang-{}.log", std::process::id()));
        let stderr = File::create(&err_path).unwrap();
        let mut child = start_piped_supervised_with_env_removals(
            &Program::Shell("sleep 60 & sleep 60"),
            &dir,
            &[],
            &[],
            &stderr,
        )
        .unwrap();
        assert_eq!(child.try_wait().unwrap(), None);
        let mut stdout = child.take_stdout().unwrap();
        child.kill_and_drain().unwrap();
        let mut rest = Vec::new();
        stdout.read_to_end(&mut rest).unwrap();
        assert!(child.try_wait().unwrap().is_some());
        drop(stderr);
        let _ = fs::remove_file(&err_path);
    }
}
