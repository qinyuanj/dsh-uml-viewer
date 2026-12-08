use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

#[derive(Clone, Debug)]
pub enum Program<'a> {
    Argv(&'a [String]),
    Shell(&'a str),
}

impl Program<'_> {
    pub fn display(&self) -> String {
        match self {
            Program::Shell(text) => text.to_string(),
            Program::Argv(argv) => argv
                .iter()
                .map(|arg| shlex_quote(arg))
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

pub fn shlex_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\"'\"'"))
    }
}

/// Quote an argument for cmd.exe so metacharacters do not split the command line.
pub fn cmd_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_@+=:,./\\".contains(c))
    {
        arg.to_string()
    } else {
        format!("\"{}\"", arg.replace('"', "\\\""))
    }
}

pub fn run(program: &Program, cwd: &Path) -> io::Result<i32> {
    Ok(execute(program, cwd, false)?.status.code().unwrap_or(1))
}

pub fn output(program: &Program, cwd: &Path) -> io::Result<Output> {
    execute(program, cwd, true)
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let mut extensions: Vec<String> = pathext
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect();
    let lower = name.to_lowercase();
    if extensions
        .iter()
        .any(|ext| lower.ends_with(&ext.to_lowercase()))
    {
        extensions = vec![String::new()];
    }
    for directory in std::env::split_paths(&path) {
        for extension in &extensions {
            let candidate = directory.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) fn npm_argv(args: &[&str]) -> Vec<String> {
    let tail: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    match which("npm") {
        Some(launcher) => match node_entry(&launcher, &tail) {
            Some((node, rest)) => std::iter::once(node.to_string_lossy().into_owned())
                .chain(rest)
                .collect(),
            None => std::iter::once(launcher.to_string_lossy().into_owned())
                .chain(tail)
                .collect(),
        },
        None => std::iter::once("npm".to_string()).chain(tail).collect(),
    }
}

pub enum Ended {
    Exited(i32),
    Timeout,
    Stopped,
}

pub struct Supervised {
    job: Job,
    process: Process,
    handles: [OwnedHandle; 3],
    attributes: Attributes,
    out: Option<File>,
    err: Option<File>,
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
    let prepared = prepare(program, cwd)?;
    spawn_prepared(
        prepared,
        cwd,
        environment,
        removed,
        Streams::File(output.try_clone()?),
    )
}

pub fn supervise(
    running: Supervised,
    timeout: Option<Duration>,
    stop: impl Fn() -> bool,
) -> io::Result<Ended> {
    let start = Instant::now();
    let Supervised {
        process,
        mut job,
        handles,
        attributes,
        ..
    } = running;
    let ended = loop {
        match unsafe { WaitForSingleObject(process.0.as_raw_handle(), 25) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                unsafe {
                    checked(GetExitCodeProcess(process.0.as_raw_handle(), &mut code))?;
                }
                break Ended::Exited(code as i32);
            }
            WAIT_TIMEOUT => {}
            _ => return Err(io::Error::last_os_error()),
        }
        if stop() {
            job.finish()?;
            break Ended::Stopped;
        }
        if timeout.is_some_and(|limit| start.elapsed() >= limit) {
            job.finish()?;
            break Ended::Timeout;
        }
    };
    job.finish()?;
    drop(job);
    drop(handles);
    drop(attributes);
    drop(process);
    Ok(ended)
}

pub struct PipedSupervised {
    stdin: Option<File>,
    stdout: Option<File>,
    job: Job,
    process: Process,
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
        self.job.finish()?;
        match unsafe { WaitForSingleObject(self.process.0.as_raw_handle(), 10_000) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(drain_timeout()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.wait_exit_code(Duration::ZERO)
    }

    pub fn wait_exit_code(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        let millis = timeout.as_millis().min(u32::MAX as u128) as u32;
        match unsafe { WaitForSingleObject(self.process.0.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                unsafe {
                    checked(GetExitCodeProcess(
                        self.process.0.as_raw_handle(),
                        &mut code,
                    ))?;
                }
                Ok(Some(code as i32))
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error()),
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
    let prepared = prepare(program, cwd)?;
    let (exe, line, env_block) = finalize_prepared(prepared, added, removed)?;
    let (child_stdin, parent_stdin) = pipe_stdin()?;
    let (parent_stdout, child_stdout) = pipe()?;
    let child_stderr = duplicate(stderr.as_raw_handle())?;
    let (job, process, attributes) = create_in_job(
        &exe,
        line,
        cwd,
        env_block.as_deref(),
        &[
            child_stdin.as_raw_handle(),
            child_stdout.as_raw_handle(),
            child_stderr.as_raw_handle(),
        ],
    )?;
    drop(attributes);
    drop(child_stdin);
    drop(child_stdout);
    drop(child_stderr);
    Ok(PipedSupervised {
        stdin: Some(parent_stdin),
        stdout: Some(parent_stdout),
        job,
        process,
    })
}

fn checked(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut text: Vec<u16> = value.encode_wide().collect();
    if text.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in process argument",
        ));
    }
    text.push(0);
    Ok(text)
}

fn quote(value: &OsStr) -> Vec<u16> {
    let mut out = vec![b'"' as u16];
    let mut slashes = 0;
    for ch in value.encode_wide() {
        if ch == b'\\' as u16 {
            slashes += 1;
        } else {
            out.extend(std::iter::repeat_n(
                b'\\' as u16,
                if ch == b'"' as u16 {
                    slashes * 2 + 1
                } else {
                    slashes
                },
            ));
            out.push(ch);
            slashes = 0;
        }
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    out.push(b'"' as u16);
    out
}

fn append_argument(line: &mut Vec<u16>, arg: &OsStr) {
    line.push(b' ' as u16);
    let needs_quotes = arg.is_empty()
        || arg
            .encode_wide()
            .any(|ch| matches!(ch, 0x20 | 0x09 | 0x0a | 0x0b | 0x22));
    if needs_quotes {
        line.extend(quote(arg));
    } else {
        line.extend(arg.encode_wide());
    }
}

fn comspec() -> OsString {
    std::env::var_os("COMSPEC").unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32/cmd.exe")
            .into_os_string()
    })
}

struct Prepared {
    exe: OsString,
    line: Vec<u16>,
    environment: Option<Vec<(OsString, OsString)>>,
}

fn prepare(program: &Program, cwd: &Path) -> io::Result<Prepared> {
    match program {
        Program::Shell(text) => {
            let exe = comspec();
            let mut line = quote(&exe);
            line.extend(OsStr::new(&format!(" /d /v:off /s /c \"{text}\"")).encode_wide());
            Ok(Prepared {
                exe,
                line,
                environment: None,
            })
        }
        Program::Argv(argv) => {
            let (first, rest) = argv
                .split_first()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty argv"))?;
            let launcher = resolve(first, cwd);
            if let Some((exe, args)) = node_entry(&launcher, rest) {
                let mut line = quote(&exe);
                for arg in &args {
                    append_argument(&mut line, OsStr::new(arg));
                }
                return Ok(Prepared {
                    exe,
                    line,
                    environment: None,
                });
            }
            if launcher.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")
            }) {
                return batch(&launcher, rest);
            }
            let exe = launcher.into_os_string();
            let mut line = quote(&exe);
            for arg in rest {
                append_argument(&mut line, OsStr::new(arg));
            }
            Ok(Prepared {
                exe,
                line,
                environment: None,
            })
        }
    }
}

fn node_entry(launcher: &Path, args: &[String]) -> Option<(OsString, Vec<String>)> {
    let stem = launcher.file_stem()?.to_str()?.to_ascii_lowercase();
    let parent = launcher.parent()?;
    let entry = if stem == "npm" || stem == "npx" {
        parent
            .join("node_modules/npm/bin")
            .join(format!("{stem}-cli.js"))
    } else if stem == "vitest" && parent.file_name().is_some_and(|name| name == ".bin") {
        let package = parent.parent()?.join("vitest");
        let text = fs::read_to_string(package.join("package.json")).ok()?;
        let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;
        let bin = manifest.get("bin")?;
        let entry = bin.as_str().or_else(|| bin.get("vitest")?.as_str())?;
        package.join(entry)
    } else {
        return None;
    };
    entry.is_file().then(|| {
        let node = parent.join("node.exe");
        let node = if node.is_file() {
            node
        } else {
            which("node").unwrap_or_else(|| PathBuf::from("node"))
        };
        (
            node.into_os_string(),
            std::iter::once(entry.to_string_lossy().into_owned())
                .chain(args.iter().cloned())
                .collect(),
        )
    })
}

fn batch(launcher: &Path, args: &[String]) -> io::Result<Prepared> {
    let exe = comspec();
    let prefix = format!("CRAPPER_ARG_{}_", std::process::id());
    let mut variables: Vec<(OsString, OsString)> = Vec::new();
    let mut line = quote(&exe);
    line.extend(OsStr::new(" /d /v:off /s /c \"").encode_wide());
    for (index, arg) in std::iter::once(&launcher.to_string_lossy().into_owned())
        .chain(args.iter())
        .enumerate()
    {
        if arg.contains(['\0', '\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Windows batch arguments cannot contain NUL or newlines",
            ));
        }
        let mut quoted = String::new();
        let mut slashes = 0;
        for ch in arg.chars() {
            if ch == '\\' {
                slashes += 1;
                continue;
            }
            if ch == '\"' {
                quoted.push_str(&"\\".repeat(slashes * 2));
                quoted.push_str("\"\"");
            } else {
                quoted.push_str(&"\\".repeat(slashes));
                quoted.push(ch);
            }
            slashes = 0;
        }
        quoted.push_str(&"\\".repeat(slashes * 2));
        let name = format!("{prefix}{index}");
        variables.push((name.clone().into(), format!("\"{quoted}\"").into()));
        line.extend(format!("%{name}% ").encode_utf16());
    }
    line.extend(OsStr::new("\"").encode_wide());
    Ok(Prepared {
        exe,
        line,
        environment: Some(variables),
    })
}

fn environment(added: Vec<(OsString, OsString)>, removed: &[OsString]) -> Vec<u16> {
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(key, _)| {
            let lower = key.to_string_lossy().to_lowercase();
            !removed
                .iter()
                .any(|other| lower == other.to_string_lossy().to_lowercase())
                && !added
                    .iter()
                    .any(|(other, _)| lower == other.to_string_lossy().to_lowercase())
        })
        .collect();
    vars.extend(added);
    vars.sort_by(|a, b| {
        a.0.to_string_lossy()
            .to_lowercase()
            .cmp(&b.0.to_string_lossy().to_lowercase())
    });
    let mut result = Vec::new();
    for (key, value) in vars {
        result.extend(key.encode_wide());
        result.push(b'=' as u16);
        result.extend(value.encode_wide());
        result.push(0);
    }
    result.push(0);
    result
}

fn resolve(name: &str, cwd: &Path) -> PathBuf {
    let path = Path::new(name);
    if path
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty())
    {
        let explicit = cwd.join(path);
        if path.extension().is_none() {
            let extensions =
                std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
            for ext in extensions.split(';').filter(|ext| !ext.is_empty()) {
                let candidate = PathBuf::from(format!("{}{ext}", explicit.display()));
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
        explicit
    } else {
        which(name).unwrap_or_else(|| path.to_path_buf())
    }
}

fn duplicate(handle: HANDLE) -> io::Result<OwnedHandle> {
    let mut copy = null_mut();
    unsafe {
        checked(DuplicateHandle(
            GetCurrentProcess(),
            handle,
            GetCurrentProcess(),
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        ))?;
    }
    owned(copy)
}

fn inherited(which: u32) -> io::Result<OwnedHandle> {
    let handle = unsafe { GetStdHandle(which) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        let file = fs::OpenOptions::new().read(true).write(true).open("NUL")?;
        duplicate(file.as_raw_handle())
    } else {
        duplicate(handle)
    }
}

fn pipe() -> io::Result<(File, OwnedHandle)> {
    let mut read = null_mut();
    let mut write = null_mut();
    unsafe {
        checked(CreatePipe(&mut read, &mut write, null(), 0))?;
    }
    let read = owned(read)?;
    let write = owned(write)?;
    let inherited_write = duplicate(write.as_raw_handle())?;
    Ok((File::from(read), inherited_write))
}

fn pipe_stdin() -> io::Result<(OwnedHandle, File)> {
    let mut read = null_mut();
    let mut write = null_mut();
    unsafe {
        checked(CreatePipe(&mut read, &mut write, null(), 0))?;
    }
    let read = owned(read)?;
    let write = owned(write)?;
    let inherited_read = duplicate(read.as_raw_handle())?;
    Ok((inherited_read, File::from(write)))
}

struct Attributes {
    storage: Vec<usize>,
    initialized: bool,
}

impl Attributes {
    fn new(handles: &[HANDLE], jobs: &[HANDLE]) -> io::Result<Self> {
        let mut bytes = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
        }
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = Self {
            storage: vec![0; bytes.div_ceil(size_of::<usize>())],
            initialized: false,
        };
        unsafe {
            checked(InitializeProcThreadAttributeList(
                attributes.ptr(),
                2,
                0,
                &mut bytes,
            ))?;
            attributes.initialized = true;
            checked(UpdateProcThreadAttribute(
                attributes.ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                std::mem::size_of_val(handles),
                null_mut(),
                null(),
            ))?;
            checked(UpdateProcThreadAttribute(
                attributes.ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                jobs.as_ptr().cast(),
                std::mem::size_of_val(jobs),
                null_mut(),
                null(),
            ))?;
        }
        Ok(attributes)
    }

    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                DeleteProcThreadAttributeList(self.ptr());
            }
        }
    }
}

struct Job {
    handle: OwnedHandle,
    drained: bool,
}

impl Job {
    fn as_raw_handle(&self) -> HANDLE {
        self.handle.as_raw_handle()
    }

    fn finish(&mut self) -> io::Result<()> {
        if self.drained {
            return Ok(());
        }
        unsafe {
            checked(TerminateJobObject(self.as_raw_handle(), 124))?;
        }
        let started = Instant::now();
        let limit = Duration::from_secs(10);
        for pid in self.process_ids()? {
            let process = match owned(unsafe { OpenProcess(0x0010_0000 | 0x1000, 0, pid) }) {
                Ok(process) => process,
                Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let mut member = 0;
            unsafe {
                checked(IsProcessInJob(
                    process.as_raw_handle(),
                    self.as_raw_handle(),
                    &mut member,
                ))?;
            }
            if member == 0 {
                continue;
            }
            let remaining = limit.saturating_sub(started.elapsed());
            match unsafe {
                WaitForSingleObject(process.as_raw_handle(), remaining.as_millis() as u32)
            } {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => return Err(drain_timeout()),
                _ => return Err(io::Error::last_os_error()),
            }
        }
        self.drained = true;
        Ok(())
    }

    fn process_ids(&self) -> io::Result<Vec<u32>> {
        let offset = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
            / size_of::<usize>();
        let mut storage = vec![0usize; offset + 64];
        loop {
            let ok = unsafe {
                QueryInformationJobObject(
                    self.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    storage.as_mut_ptr().cast(),
                    std::mem::size_of_val(storage.as_slice()) as u32,
                    null_mut(),
                )
            };
            if ok != 0 {
                let info = unsafe { &*storage.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
                let count = info.NumberOfProcessIdsInList as usize;
                return Ok(storage[offset..offset + count]
                    .iter()
                    .map(|pid| *pid as u32)
                    .collect());
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(error);
            }
            storage.resize(storage.len() * 2, 0);
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.drained {
            unsafe {
                TerminateJobObject(self.as_raw_handle(), 124);
            }
        }
    }
}

fn drain_timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the process job did not terminate within 10 seconds",
    )
}

fn job() -> io::Result<Job> {
    let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        checked(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ))?;
    }
    Ok(Job {
        handle: job,
        drained: false,
    })
}

struct Process(OwnedHandle);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            if WaitForSingleObject(self.0.as_raw_handle(), 0) != WAIT_OBJECT_0 {
                TerminateProcess(self.0.as_raw_handle(), 1);
                WaitForSingleObject(self.0.as_raw_handle(), INFINITE);
            }
        }
    }
}

fn finalize_prepared(
    prepared: Prepared,
    added: &[(OsString, OsString)],
    removed: &[OsString],
) -> io::Result<(OsString, Vec<u16>, Option<Vec<u16>>)> {
    let Prepared {
        exe,
        mut line,
        environment: base_env,
    } = prepared;
    if line.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "NUL in process argument",
        ));
    }
    line.push(0);
    let mut overrides = base_env.unwrap_or_default();
    overrides.extend_from_slice(added);
    let env_block = if overrides.is_empty() && removed.is_empty() {
        None
    } else {
        Some(environment(overrides, removed))
    };
    Ok((exe, line, env_block))
}

fn create_in_job(
    exe: &OsStr,
    mut line: Vec<u16>,
    cwd: &Path,
    env_block: Option<&[u16]>,
    handles: &[HANDLE; 3],
) -> io::Result<(Job, Process, Attributes)> {
    let exe = wide(exe)?;
    let cwd = wide(cwd.as_os_str())?;
    let job = job()?;
    let jobs = [job.as_raw_handle()];
    let mut attributes = Attributes::new(handles, &jobs)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.ptr();
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        checked(CreateProcessW(
            exe.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | EXTENDED_STARTUPINFO_PRESENT
                | if env_block.is_some() {
                    CREATE_UNICODE_ENVIRONMENT
                } else {
                    0
                },
            env_block.map_or(null(), <[u16]>::as_ptr).cast_mut().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        ))?;
    }
    let process = Process(owned(info.hProcess)?);
    let thread = owned(info.hThread)?;
    unsafe {
        if ResumeThread(thread.as_raw_handle()) == u32::MAX {
            return Err(io::Error::last_os_error());
        }
    }
    drop(thread);
    Ok((job, process, attributes))
}

enum Streams {
    Capture,
    Inherit,
    File(File),
}

fn spawn_prepared(
    prepared: Prepared,
    cwd: &Path,
    added: &[(OsString, OsString)],
    removed: &[OsString],
    streams: Streams,
) -> io::Result<Supervised> {
    let (exe, line, env_block) = finalize_prepared(prepared, added, removed)?;
    let stdin = match streams {
        Streams::Capture | Streams::File(_) => {
            let file = File::open("NUL")?;
            duplicate(file.as_raw_handle())?
        }
        Streams::Inherit => inherited(STD_INPUT_HANDLE)?,
    };
    let (out_reader, stdout) = match streams {
        Streams::Capture => {
            let (read, write) = pipe()?;
            (Some(read), write)
        }
        Streams::File(ref file) => (None, duplicate(file.as_raw_handle())?),
        Streams::Inherit => (None, inherited(STD_OUTPUT_HANDLE)?),
    };
    let (err_reader, stderr) = match streams {
        Streams::Capture => {
            let (read, write) = pipe()?;
            (Some(read), write)
        }
        Streams::File(ref file) => (None, duplicate(file.as_raw_handle())?),
        Streams::Inherit => (None, inherited(STD_ERROR_HANDLE)?),
    };
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let (job, process, attributes) =
        create_in_job(&exe, line, cwd, env_block.as_deref(), &handles)?;
    Ok(Supervised {
        job,
        process,
        handles: [stdin, stdout, stderr],
        attributes,
        out: out_reader,
        err: err_reader,
    })
}

fn reader(file: Option<File>) -> Option<std::thread::JoinHandle<io::Result<Vec<u8>>>> {
    file.map(|mut file| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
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
    let prepared = prepare(program, cwd)?;
    let running = spawn_prepared(
        prepared,
        cwd,
        &[],
        &[],
        if capture {
            Streams::Capture
        } else {
            Streams::Inherit
        },
    )?;
    let Supervised {
        process,
        mut job,
        handles,
        attributes,
        out,
        err,
    } = running;
    let out = reader(out);
    let err = reader(err);
    let waited = unsafe { WaitForSingleObject(process.0.as_raw_handle(), INFINITE) };
    if waited != WAIT_OBJECT_0 {
        return Err(io::Error::last_os_error());
    }
    let mut code = 0;
    unsafe {
        checked(GetExitCodeProcess(process.0.as_raw_handle(), &mut code))?;
    }
    job.finish()?;
    drop(job);
    drop(handles);
    drop(attributes);
    let out = finish(out);
    let err = finish(err);
    Ok(Output {
        status: ExitStatus::from_raw(code),
        stdout: out?,
        stderr: err?,
    })
}

#[cfg(test)]
mod piped_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn piped_supervised_streams_stdin_stdout_and_reports_exit_code() {
        let dir = std::env::temp_dir();
        let err_path = dir.join(format!("qc-piped-err-{}.log", std::process::id()));
        let stderr = File::create(&err_path).unwrap();
        let mut child = start_piped_supervised_with_env_removals(
            &Program::Shell("findstr \"^\" & exit /b 7"),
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
            &Program::Shell("ping -n 60 127.0.0.1 >nul"),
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
