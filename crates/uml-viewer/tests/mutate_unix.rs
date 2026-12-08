#![cfg(unix)]
#![allow(clippy::disallowed_methods)]

use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

struct Watched(i32);
impl Watched {
    fn open(pid: u32) -> Self {
        Self(pid as i32)
    }
    fn ended(&self) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if unsafe { kill(self.0, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
    fn kill_now(&self) {
        unsafe {
            if kill(self.0, 0) == 0 {
                kill(self.0, 9);
            }
        }
    }
}
impl Drop for Watched {
    fn drop(&mut self) {
        self.kill_now();
    }
}

struct Cli(Child);
impl Drop for Cli {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const HELPER: &str = r#"
use std::{env, fs, io::Write, path::Path, process::Command, time::Duration};
fn main() {
    let mode = env::args().nth(1).unwrap();
    if mode == "sleep" {
        std::thread::sleep(Duration::from_secs(120));
        return;
    }
    let child = Command::new(env::current_exe().unwrap()).arg("sleep")
        .stdin(std::process::Stdio::null()).spawn().unwrap();
    let mut file = fs::OpenOptions::new().create(true).append(true).open(arg(2)).unwrap();
    file.write_all(format!("{} {}\n", std::process::id(), child.id()).as_bytes()).unwrap();
    if Path::new(&env::var("MUTATOR_VIEW").unwrap()).join("mutation").is_file() {
        std::thread::sleep(Duration::from_secs(120));
    } else {
        std::thread::sleep(Duration::from_secs(1));
    }
}
fn arg(n: usize) -> String { env::args().nth(n).unwrap() }
"#;

struct Fixture {
    directory: PathBuf,
    temporary: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "mutate-unix-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let project = directory.join("project");
        fs::create_dir_all(project.join("app/src")).unwrap();
        let temporary = directory.join("tmp");
        fs::create_dir_all(&temporary).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            "[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        fs::write(
            project.join("app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(
            project.join("app/src/lib.rs"),
            "pub fn twice(x: i64) -> i64 {\n    x + x\n}\n",
        )
        .unwrap();
        let source = directory.join("helper.rs");
        fs::write(&source, HELPER).unwrap();
        let status = Command::new("rustc")
            .arg("--edition=2021")
            .arg(&source)
            .arg("-o")
            .arg(directory.join("helper"))
            .status()
            .unwrap();
        assert!(status.success(), "compile the fixture helper");
        Self {
            directory,
            temporary,
        }
    }
    fn project(&self) -> PathBuf {
        self.directory.join("project")
    }
    fn command(&self) -> String {
        format!(
            "\"{}\" hang \"{}\"",
            self.directory.join("helper").display(),
            self.directory.join("pids.txt").display()
        )
    }
    fn spawn(&self) -> Cli {
        let stdout = fs::File::create(self.directory.join("cli.stdout")).unwrap();
        let stderr = fs::File::create(self.directory.join("cli.stderr")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_uml-viewer"));
        command
            .arg("mutate")
            .arg("--root")
            .arg(self.project())
            .args(["--no-coverage", "--mutate-all", "--test-command"])
            .arg(self.command())
            .arg("app/src/lib.rs")
            .stdout(stdout)
            .stderr(stderr)
            .env("TMPDIR", &self.temporary)
            .env("TMP", &self.temporary)
            .env("TEMP", &self.temporary);
        Cli(command.spawn().unwrap())
    }
    fn pids(&self) -> Vec<u32> {
        fs::read_to_string(self.directory.join("pids.txt"))
            .map(|text| {
                text.split_whitespace()
                    .flat_map(str::parse::<u32>)
                    .collect()
            })
            .unwrap_or_default()
    }
    fn scratch_roots(&self, pid: u32) -> Vec<PathBuf> {
        let prefix = format!("mutator-{pid}-");
        fs::read_dir(&self.temporary)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
            })
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let name = self
            .directory
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !self.directory.starts_with(std::env::temp_dir())
            || !name.starts_with("mutate-unix-cli-")
        {
            eprintln!("Not removing unexpected path {}", self.directory.display());
            return;
        }
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn wait_for(condition: impl Fn() -> bool, what: &str) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn sigterm_interrupts_the_run_kills_descendants_and_removes_copies() {
    let fixture = Fixture::new();
    let mut cli = fixture.spawn();
    wait_for(|| !fixture.pids().is_empty(), "the mutant started");
    let watched: Vec<Watched> = fixture
        .pids()
        .iter()
        .map(|pid| Watched::open(*pid))
        .collect();
    let pid = cli.0.id();
    unsafe {
        assert_eq!(kill(pid as i32, 15), 0, "send SIGTERM to CLI");
    }
    let status = cli.0.wait().unwrap();
    assert_eq!(status.code(), Some(143), "128 + SIGTERM(15)");
    let stderr = fs::read_to_string(fixture.directory.join("cli.stderr")).unwrap();
    assert!(stderr.contains("Interrupted by SIGTERM"), "{stderr}");
    assert!(
        !stderr.contains("Cannot remove mutation scratch"),
        "the interrupted run could not remove its copies: {stderr}"
    );
    for process in &watched {
        assert!(process.ended(), "a mutant or grandchild survived SIGTERM");
    }
    assert_eq!(
        fixture.scratch_roots(pid),
        Vec::<PathBuf>::new(),
        "SIGTERM left scratch copies behind: {stderr}"
    );
    assert!(!fixture.project().join(".metrics/mutate/app.edn").exists());
}

#[test]
fn abrupt_sigkill_releases_flock_and_next_run_sweeps_stale_copies() {
    let fixture = Fixture::new();
    let mut cli = fixture.spawn();
    wait_for(|| !fixture.pids().is_empty(), "the mutant started");
    let watched: Vec<Watched> = fixture
        .pids()
        .iter()
        .map(|pid| Watched::open(*pid))
        .collect();
    let pid = cli.0.id();
    cli.0.kill().unwrap();
    cli.0.wait().unwrap();
    // On POSIX, SIGKILL of the CLI cannot run its Drop handler to kill a
    // child running in its own process group; clean up the test helper
    // explicitly before verifying stale-slot reclamation.
    for process in &watched {
        process.kill_now();
    }
    for process in &watched {
        assert!(process.ended(), "helper cleanup timed out");
    }
    let abandoned = fixture.scratch_roots(pid);
    assert!(!abandoned.is_empty(), "the killed run left its copies");
    let temporary = fixture.temporary.to_string_lossy().into_owned();
    let environment = [
        ("TMPDIR", temporary.as_str()),
        ("TMP", temporary.as_str()),
        ("TEMP", temporary.as_str()),
    ];
    let output = crate::binary_env(
        [
            "mutate",
            "--root",
            &fixture.project().to_string_lossy(),
            "--scan",
            "app/src/lib.rs",
        ],
        &environment,
    );
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(
        fixture.scratch_roots(pid),
        Vec::<PathBuf>::new(),
        "the next run did not sweep the killed run's copies: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!fixture.project().join(".metrics/mutate/app.edn").exists());
}
