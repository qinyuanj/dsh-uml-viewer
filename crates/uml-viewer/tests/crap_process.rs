use super::crap::{Project, canonical};
#[cfg(windows)]
use std::ffi::c_void;
use std::fs;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn TerminateProcess(handle: *mut c_void, code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

#[cfg(windows)]
struct Descendant(*mut c_void);
#[cfg(windows)]
impl Descendant {
    fn open(pid: u32) -> Self {
        let handle = unsafe { OpenProcess(0x0010_0001, 0, pid) };
        if handle.is_null() {
            assert_eq!(Some(87), std::io::Error::last_os_error().raw_os_error());
        }
        Self(handle)
    }

    fn ended(&self) -> bool {
        self.0.is_null() || unsafe { WaitForSingleObject(self.0, 5_000) } == 0
    }
}
#[cfg(windows)]
impl Drop for Descendant {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                if WaitForSingleObject(self.0, 0) != 0 {
                    TerminateProcess(self.0, 1);
                    WaitForSingleObject(self.0, 5_000);
                }
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(unix)]
struct Descendant(i32);
#[cfg(unix)]
impl Descendant {
    fn open(pid: u32) -> Self {
        Self(pid as i32)
    }

    fn ended(&self) -> bool {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if unsafe { kill(self.0, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}
#[cfg(unix)]
impl Drop for Descendant {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe {
            if kill(self.0, 0) == 0 {
                kill(self.0, 9);
            }
        }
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
use std::{env, fs, process::{Command, Stdio}, thread, time::Duration};
fn main() {
    let mode = env::args().nth(1).unwrap();
    if mode == "sleep" {
        thread::sleep(Duration::from_secs(120));
        return;
    }
    if mode == "rev-parse" || mode == "status" {
        let child = Command::new(env::current_exe().unwrap()).arg("sleep").stdin(Stdio::null()).spawn().unwrap();
        fs::write(format!("captured-{mode}.pid"), child.id().to_string()).unwrap();
        if mode == "rev-parse" { println!("{}", env::current_dir().unwrap().display()); }
        else { print!("?? src/a.rs\0"); }
        return;
    }
    let child = Command::new(env::current_exe().unwrap()).arg("sleep")
        .stdin(Stdio::null()).spawn().unwrap();
    fs::write("grandchild.pid", child.id().to_string()).unwrap();
    fs::write("leader.pid", std::process::id().to_string()).unwrap();
    println!("leader stdout");
    eprintln!("leader stderr");
    if mode == "wait" { thread::sleep(Duration::from_secs(120)); }
    fs::create_dir_all("coverage").unwrap();
    fs::write("coverage/lcov.info", "SF:src/a.rs\nFN:1,value\nFNDA:1,value\nFNF:1\nFNH:1\nDA:1,1\nLF:1\nLH:1\nend_of_record\n").unwrap();
}
"#;

fn launch(project: &Project, mode: &str) -> Cli {
    project.write("src/a.rs", "pub fn value() -> i32 { 42 }\n");
    let source = project.write("helper/process.rs", HELPER);
    #[cfg(windows)]
    let executable = project.root.join("helper/coverage helper 中.exe");
    #[cfg(not(windows))]
    let executable = project.root.join("helper/coverage helper 中");
    let status = Command::new("rustc")
        .arg("--edition=2024")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .status()
        .unwrap();
    assert!(status.success(), "compile the native coverage fixture");
    let executable = canonical(&executable);
    let command = format!("\"{}\" {mode}", executable.display());
    let stdout = fs::File::create(project.root.join("cli.stdout")).unwrap();
    let stderr = fs::File::create(project.root.join("cli.stderr")).unwrap();
    Cli(Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .arg("crap")
        .arg("--root")
        .arg(&project.root)
        .arg("--coverage-command")
        .arg(command)
        .current_dir(&project.root)
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap())
}

fn pid(path: &Path) -> u32 {
    let start = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.parse()
        {
            return pid;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "PID never written: {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn normal_coverage_shell_exit_ends_descendants_and_preserves_streams() {
    let project = Project::new();
    let mut cli = launch(&project, "exit");
    let descendant = Descendant::open(pid(&project.root.join("grandchild.pid")));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = cli.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "CLI did not return after shell exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    let stderr = fs::read_to_string(project.root.join("cli.stderr")).unwrap();
    assert!(status.success(), "{stderr}");
    assert!(
        descendant.ended(),
        "coverage descendant survived normal shell exit"
    );
    assert!(
        fs::read_to_string(project.root.join("cli.stdout"))
            .unwrap()
            .contains("leader stdout")
    );
    assert!(stderr.contains("leader stderr"));
    assert!(project.snapshot().is_some());
}

#[test]
fn captured_git_returns_after_leader_exit_and_ends_pipe_holding_descendants() {
    let project = Project::new();
    project.write("src/a.rs", "pub fn value() -> i32 { 42 }\n");
    let source = project.write("helper/git.rs", HELPER);
    #[cfg(windows)]
    let git = project.root.join("helper/git.exe");
    #[cfg(not(windows))]
    let git = project.root.join("helper/git");
    let status = Command::new("rustc")
        .arg("--edition=2024")
        .arg(&source)
        .arg("-o")
        .arg(&git)
        .status()
        .unwrap();
    assert!(status.success());
    let path = std::env::join_paths(std::iter::once(git.parent().unwrap().to_path_buf()).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    let stdout = fs::File::create(project.root.join("cli.stdout")).unwrap();
    let stderr = fs::File::create(project.root.join("cli.stderr")).unwrap();
    let mut cli = Cli(Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .arg("crap")
        .arg("--root")
        .arg(&project.root)
        .args(["--changed", "--no-coverage", "-s", "src"])
        .env("PATH", path)
        .current_dir(&project.root)
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap());
    let start = Instant::now();
    while cli.0.try_wait().unwrap().is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "captured Git waited for descendant pipe EOF"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let result = cli.0.wait().unwrap();
    for mode in ["rev-parse", "status"] {
        let child = Descendant::open(pid(&project.root.join(format!("captured-{mode}.pid"))));
        assert!(child.ended(), "captured Git descendant survived");
    }
    assert!(
        result.success(),
        "{}",
        fs::read_to_string(project.root.join("cli.stderr")).unwrap()
    );
    assert_eq!(project.names(), vec!["value"]);
}

#[cfg(windows)]
#[test]
fn abrupt_cli_termination_ends_coverage_descendants() {
    let project = Project::new();
    let mut cli = launch(&project, "wait");
    let descendant = Descendant::open(pid(&project.root.join("grandchild.pid")));
    let leader = Descendant::open(pid(&project.root.join("leader.pid")));
    cli.0.kill().unwrap();
    let status = cli.0.wait().unwrap();
    assert!(!status.success());
    assert!(
        leader.ended(),
        "coverage shell survived abrupt CLI termination"
    );
    assert!(
        descendant.ended(),
        "coverage descendant survived abrupt CLI termination"
    );
}

#[cfg(windows)]
const NPM_CLI_JS: &str = r#"const fs = require('node:fs');
const { spawnSync } = require('node:child_process');
if (process.argv[2] !== 'test') process.exit(1);
const manifest = JSON.parse(fs.readFileSync('package.json', 'utf8'));
const cmd = manifest.scripts && manifest.scripts.test;
if (!cmd) process.exit(1);
const result = spawnSync(cmd, { shell: true, stdio: 'inherit' });
process.exit(result.status ?? 1);
"#;

#[cfg(windows)]
const NPX_CLI_JS: &str = r#"const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const args = process.argv.slice(2);
let reportsDir = null;
let index = 0;
while (index < args.length) {
  const arg = args[index];
  if (arg === '--yes' || arg === 'c8' || arg.startsWith('--reporter=')) {
    index += 1;
  } else if (arg === '--reports-dir') {
    reportsDir = args[index + 1];
    index += 2;
  } else {
    break;
  }
}
const cmd = args[index];
const childArgs = args.slice(index + 1);
if (!cmd || !reportsDir) process.exit(1);
let result;
if (/\.(?:com|exe)$/i.test(cmd)) {
  result = spawnSync(cmd, childArgs, { stdio: 'inherit', windowsHide: true });
} else {
  const quote = (value) => '"' + String(value).replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, '$1$1') + '"';
  const shellCommand = [cmd, ...childArgs].map(quote).join(' ');
  result = spawnSync(
    process.env.COMSPEC || 'cmd.exe',
    ['/d', '/e:on', '/v:off', '/s', '/c', `"${shellCommand}"`],
    { stdio: 'inherit', windowsHide: true, windowsVerbatimArguments: true }
  );
}
if (result.error) {
  console.error(result.error);
  process.exit(1);
}
const code = result.status ?? 1;
if (code !== 0) process.exit(code);
fs.mkdirSync(reportsDir, { recursive: true });
fs.writeFileSync(
  path.join(reportsDir, 'lcov.info'),
  'SF:src/book.ts\nDA:1,1\nDA:2,1\nDA:3,1\nend_of_record\n'
);
"#;

#[cfg(windows)]
fn install_c8_tool_bin(bin: &Path) -> std::ffi::OsString {
    let node_src = std::env::split_paths(&std::env::var_os("PATH").expect("PATH is set"))
        .map(|dir| dir.join("node.exe"))
        .find(|candidate| candidate.is_file())
        .expect("node.exe must be on PATH");
    let npm_dir = bin.join("node_modules/npm/bin");
    fs::create_dir_all(&npm_dir).unwrap();
    let node_dst = bin.join("node.exe");
    if fs::hard_link(&node_src, &node_dst).is_err() {
        fs::copy(&node_src, &node_dst).unwrap();
    }
    fs::write(
        bin.join("npm.cmd"),
        "@echo off\r\n\"%~dp0node.exe\" \"%~dp0node_modules\\npm\\bin\\npm-cli.js\" %*\r\n",
    )
    .unwrap();
    fs::write(
        bin.join("npx.cmd"),
        "@echo off\r\n\"%~dp0node.exe\" \"%~dp0node_modules\\npm\\bin\\npx-cli.js\" %*\r\n",
    )
    .unwrap();
    fs::write(
        bin.join("node_modules/npm/package.json"),
        "{\"name\":\"npm\",\"type\":\"commonjs\"}\n",
    )
    .unwrap();
    fs::write(npm_dir.join("npm-cli.js"), NPM_CLI_JS).unwrap();
    fs::write(npm_dir.join("npx-cli.js"), NPX_CLI_JS).unwrap();
    std::env::join_paths(
        std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )),
    )
    .unwrap()
}

#[cfg(windows)]
#[test]
fn typescript_c8_invokes_npm_without_breaking_percent_dp0() {
    let project = Project::new();
    let bin = project.root.parent().unwrap().join("tool-bin");
    let path = install_c8_tool_bin(&bin);
    project.write(
        "package.json",
        "{\"name\":\"fixture\",\"private\":true,\"scripts\":{\"test\":\"node test.js\"}}\n",
    );
    project.write(
        "src/book.ts",
        "export function twice(x: number): number {\n  return x + x;\n}\n",
    );
    project.write(
        "test.js",
        "const fs = require('node:fs');\nif (!fs.existsSync('src/book.ts')) process.exit(1);\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .arg("crap")
        .arg("--root")
        .arg(&project.root)
        .env("PATH", path)
        .current_dir(&project.root)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "stderr:\n{err}");
    assert!(!err.contains("coverage exited"), "stderr:\n{err}");
    let snapshot = project.snapshot().expect("a published crap.edn snapshot");
    assert!(
        snapshot.contains(":coverage 100.0"),
        "expected measured coverage in snapshot:\n{snapshot}\nstderr:\n{err}"
    );
}
