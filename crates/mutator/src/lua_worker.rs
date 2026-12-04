use crate::{
    copies::{Failure, View},
    copies::{PreparedSlot, Slot},
    engine::{self, Command},
    interrupts, scratch,
    workers::Workers,
};
use quality_core::{
    paths::{relative_posix, resolve},
    process::{self, PipedSupervised, Program},
    serde_json::{self, Value},
};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const WORKER_SCRIPT: &str = include_str!("../../../embedded-assets/mutator/lua_worker.lua");
const PROTO_PREFIX: &str = "__MUTATOR_LUA_WORKER__:";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_SLICE: Duration = Duration::from_millis(25);
const EXIT_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn persistent_disabled() -> bool {
    std::env::var("MUTATOR_LUA_NO_PERSISTENT").as_deref() == Ok("1")
}

pub(crate) fn dep_prune_disabled() -> bool {
    std::env::var("MUTATOR_LUA_NO_DEP_PRUNE").as_deref() == Ok("1")
}

fn mutated_file_relative(cwd: &Path, file: &Path) -> Option<String> {
    let relative = relative_posix(&resolve(file), &resolve(cwd))?;
    if relative.is_empty()
        || relative
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    Some(relative)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LuaCommand {
    pub interpreter: String,
    pub env_overrides: Vec<(OsString, OsString)>,
    pub busted_task: Option<String>,
    pub keep_going: bool,
    pub specs: Vec<String>,
}

pub(crate) fn parse_command(command: &Command) -> Option<LuaCommand> {
    let Command::Argv(argv) = command else {
        return None;
    };
    let mut index = 0;
    let mut env_overrides = Vec::new();
    if argv.get(index).map(String::as_str) == Some("env") {
        index += 1;
        while let Some(entry) = argv.get(index) {
            if let Some((key, value)) = entry.split_once('=')
                && !key.is_empty()
                && key
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                env_overrides.push((OsString::from(key), OsString::from(value)));
                index += 1;
            } else {
                break;
            }
        }
    }
    let interpreter = argv.get(index)?.clone();
    index += 1;
    if argv.get(index).map(String::as_str) != Some("-e") {
        return None;
    }
    index += 1;
    let loader = argv.get(index)?;
    if !loader.contains("busted.runner") {
        return None;
    }
    index += 1;
    if argv.get(index).map(String::as_str) != Some("--")
        || argv.get(index + 1).map(String::as_str) != Some("busted")
        || argv.get(index + 2).map(String::as_str) != Some("--ignore-lua")
    {
        return None;
    }
    index += 3;

    let mut busted_task = None;
    let mut keep_going = true;
    let mut specs = Vec::new();
    while let Some(arg) = argv.get(index) {
        match arg.as_str() {
            "--run" => {
                let task = argv.get(index + 1)?;
                busted_task = Some(task.clone());
                index += 2;
            }
            "--no-keep-going" => {
                keep_going = false;
                index += 1;
            }
            "--keep-going" => {
                keep_going = true;
                index += 1;
            }
            other if other.starts_with('-') => {
                return None;
            }
            _ => {
                specs.push(arg.clone());
                index += 1;
            }
        }
    }
    Some(LuaCommand {
        interpreter,
        env_overrides,
        busted_task,
        keep_going,
        specs,
    })
}

pub(crate) fn supports(command: &Command) -> bool {
    !persistent_disabled() && parse_command(command).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct WorkerKey {
    cwd: PathBuf,
    interpreter: String,
    env_overrides: Vec<(OsString, OsString)>,
    busted_task: Option<String>,
}

enum ReaderEvent {
    Line(String),
    Eof,
    Error,
}

enum WaitResult {
    Event(ReaderEvent),
    Timeout,
    Interrupted,
}

fn recv_event(rx: &mpsc::Receiver<ReaderEvent>, timeout: Option<Duration>) -> WaitResult {
    let started = Instant::now();
    loop {
        if interrupts::pending().is_some() {
            return WaitResult::Interrupted;
        }
        let wait = match timeout {
            Some(limit) => {
                let remaining = limit.saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    return WaitResult::Timeout;
                }
                remaining.min(POLL_SLICE)
            }
            None => POLL_SLICE,
        };
        match rx.recv_timeout(wait) {
            Ok(event) => return WaitResult::Event(event),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return WaitResult::Event(ReaderEvent::Eof);
            }
        }
    }
}

struct WorkerProcess {
    key: WorkerKey,
    child: PipedSupervised,
    stdin: Option<File>,
    rx: mpsc::Receiver<ReaderEvent>,
    reader: Option<JoinHandle<()>>,
    deps_sent: bool,
}

impl WorkerProcess {
    fn spawn(key: WorkerKey, prepared: &PreparedSlot) -> Result<Result<Self, ()>, Failure> {
        let script_path = prepared.beside.join("lua_worker.lua");
        fs::write(&script_path, WORKER_SCRIPT).map_err(|error| {
            Failure::Message(format!("Cannot write Lua worker script: {error}"))
        })?;
        scratch::force_remove(&prepared.output_path)
            .map_err(|error| Failure::Message(error.to_string()))?;
        let stderr = scratch::private_file(&prepared.output_path)
            .map_err(|error| Failure::Message(error.to_string()))?;

        let mut argv = vec![
            key.interpreter.clone(),
            script_path.to_string_lossy().into_owned(),
            "--ignore-lua".to_string(),
        ];
        if let Some(task) = &key.busted_task {
            argv.push("--run".to_string());
            argv.push(task.clone());
        }
        let mut environment = prepared.environment.clone();
        environment.extend(key.env_overrides.iter().cloned());

        let mut child = match process::start_piped_supervised_with_env_removals(
            &Program::Argv(&argv),
            &prepared.cwd,
            &environment,
            &crate::child_env::inherited_removals(),
            &stderr,
        ) {
            Ok(child) => child,
            Err(_) => return Ok(Err(())),
        };
        drop(stderr);

        let stdin = child.take_stdin();
        let Some(stdout) = child.take_stdout() else {
            let _ = child.kill_and_drain();
            return Ok(Err(()));
        };
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut buf = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match buf.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(ReaderEvent::Eof);
                        break;
                    }
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(['\r', '\n']);
                        if let Some(payload) = trimmed.strip_prefix(PROTO_PREFIX)
                            && tx.send(ReaderEvent::Line(payload.to_string())).is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(ReaderEvent::Error);
                        break;
                    }
                }
            }
        });

        let mut worker = Self {
            key,
            child,
            stdin,
            rx,
            reader: Some(reader),
            deps_sent: false,
        };

        match recv_event(&worker.rx, Some(STARTUP_TIMEOUT)) {
            WaitResult::Interrupted => {
                worker.stop();
                Err(Failure::Interrupted)
            }
            WaitResult::Event(ReaderEvent::Line(payload)) => {
                let ready = serde_json::from_str::<Value>(&payload)
                    .ok()
                    .and_then(|value| value.get("ready").and_then(Value::as_bool))
                    == Some(true);
                if ready {
                    Ok(Ok(worker))
                } else {
                    worker.stop();
                    Ok(Err(()))
                }
            }
            WaitResult::Timeout | WaitResult::Event(ReaderEvent::Eof | ReaderEvent::Error) => {
                worker.stop();
                Ok(Err(()))
            }
        }
    }

    fn send_request(
        &mut self,
        specs: &[String],
        keep_going: bool,
        mutated_file: Option<&str>,
        record_deps: bool,
        init_deps: Option<&Value>,
    ) -> std::io::Result<()> {
        let mut object = serde_json::Map::new();
        object.insert("specs".to_string(), serde_json::json!(specs));
        object.insert("keep_going".to_string(), Value::Bool(keep_going));
        if let Some(file) = mutated_file {
            object.insert("mutated_file".to_string(), Value::String(file.to_string()));
        }
        if record_deps {
            object.insert("record_deps".to_string(), Value::Bool(true));
        }
        if let Some(deps) = init_deps
            && !self.deps_sent
        {
            object.insert("init_deps".to_string(), deps.clone());
            self.deps_sent = true;
        }
        let payload = Value::Object(object);
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "worker stdin closed",
            ));
        };
        writeln!(stdin, "{payload}")?;
        stdin.flush()
    }

    fn stop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill_and_drain();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(crate) struct LuaSlotWorker {
    prepared: Option<PreparedSlot>,
    worker: Option<WorkerProcess>,
    last_mutated: Option<PathBuf>,
    slot_dirty: bool,
    fallback_only: bool,
}

impl LuaSlotWorker {
    pub(crate) fn new() -> Self {
        Self {
            prepared: None,
            worker: None,
            last_mutated: None,
            slot_dirty: true,
            fallback_only: false,
        }
    }

    fn stop_worker(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            worker.stop();
        }
    }

    fn reset_dirty(&mut self) {
        self.stop_worker();
        self.prepared = None;
        self.last_mutated = None;
        self.slot_dirty = true;
    }

    fn ensure_ready(
        &mut self,
        view: &View,
        root: &Path,
        cwd: &Path,
        command_display: &str,
        key: WorkerKey,
    ) -> Result<bool, Failure> {
        let key_changed = self.worker.as_ref().is_some_and(|worker| worker.key != key);
        if key_changed {
            self.reset_dirty();
        }

        if self.slot_dirty || self.prepared.is_none() {
            self.stop_worker();
            let slot = Slot::reused(&view.directory);
            let prepared = slot.prepare_pristine(root, cwd, command_display)?;
            self.prepared = Some(prepared);
            self.last_mutated = None;
            self.slot_dirty = false;
        }

        if self.worker.is_none() {
            let prepared = self.prepared.as_ref().expect("slot was prepared");
            match WorkerProcess::spawn(key, prepared)? {
                Ok(worker) => {
                    self.worker = Some(worker);
                }
                Err(()) => {
                    self.fallback_only = true;
                    self.reset_dirty();
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn sync_mutation(
        &mut self,
        view: &View,
        root: &Path,
        site: Option<(&Path, &str)>,
    ) -> Result<(), Failure> {
        let slot = Slot::reused(&view.directory);
        match site {
            Some((file, source)) => {
                if self.last_mutated.as_deref() != Some(file)
                    && let Some(previous) = self.last_mutated.take()
                {
                    slot.restore_file(root, &previous)
                        .map_err(|error| Failure::Message(error.to_string()))?;
                }
                slot.apply_file_mutation(root, file, source)
                    .map_err(|error| Failure::Message(error.to_string()))?;
                self.last_mutated = Some(file.to_path_buf());
            }
            None => {
                if let Some(previous) = self.last_mutated.take() {
                    slot.restore_file(root, &previous)
                        .map_err(|error| Failure::Message(error.to_string()))?;
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_with_deps(
        &mut self,
        view: &View,
        root: &Path,
        cwd: &Path,
        command: &Command,
        site: Option<(&Path, &str)>,
        timeout: Option<Duration>,
        shared: Option<&SharedDeps>,
    ) -> Result<(i32, Duration, String), Failure> {
        if persistent_disabled() || self.fallback_only {
            return engine::execute(view, root, cwd, command, site, timeout);
        }
        let Some(parsed) = parse_command(command) else {
            return engine::execute(view, root, cwd, command, site, timeout);
        };

        let key = WorkerKey {
            cwd: cwd.to_path_buf(),
            interpreter: parsed.interpreter.clone(),
            env_overrides: parsed.env_overrides.clone(),
            busted_task: parsed.busted_task.clone(),
        };
        let display = command.display();

        // Warm this slot's copy and persistent Lua interpreter before entering
        // dep discovery so other workers boot in parallel instead of blocking
        // on `discovery_lock`.
        if !self.ensure_ready(view, root, cwd, &display, key.clone())? {
            return engine::execute(view, root, cwd, command, site, timeout);
        }

        if !dep_prune_disabled()
            && site.is_some()
            && (parsed.specs.is_empty() || parsed.specs.len() > 2)
            && let Some(shared) = shared
            && shared.get(&key).is_none()
        {
            self.discover_deps_once(view, root, cwd, &display, &key, shared, timeout)?;
        }

        let want_record_deps = !dep_prune_disabled()
            && site.is_none()
            && parsed.specs.is_empty()
            && shared.is_none_or(|cache| cache.get(&key).is_none());
        let init_deps = if dep_prune_disabled() || want_record_deps {
            None
        } else {
            shared.and_then(|cache| cache.get_ready(&key))
        };
        let mutated_file = site.and_then(|(file, _)| mutated_file_relative(cwd, file));

        for attempt in 0..2 {
            if !self.ensure_ready(view, root, cwd, &display, key.clone())? {
                return engine::execute(view, root, cwd, command, site, timeout);
            }
            self.sync_mutation(view, root, site)?;

            let started = Instant::now();
            let send_ok = self.worker.as_mut().expect("worker ready").send_request(
                &parsed.specs,
                parsed.keep_going,
                mutated_file.as_deref(),
                want_record_deps,
                init_deps.as_deref(),
            );
            if send_ok.is_err() {
                self.reset_dirty();
                if attempt == 0 {
                    continue;
                }
                return engine::execute(view, root, cwd, command, site, timeout);
            }

            let event = {
                let worker = self.worker.as_ref().expect("worker ready");
                recv_event(&worker.rx, timeout)
            };
            match event {
                WaitResult::Interrupted => {
                    self.reset_dirty();
                    return Err(Failure::Interrupted);
                }
                WaitResult::Timeout => {
                    self.reset_dirty();
                    return Ok((124, started.elapsed(), String::new()));
                }
                WaitResult::Event(ReaderEvent::Line(payload)) => {
                    if let Some((code, dirty, deps)) = parse_verdict(&payload) {
                        if want_record_deps && let Some(shared) = shared {
                            if code == 0 && !dirty {
                                shared.insert(key.clone(), deps.map(Arc::new));
                            } else {
                                shared.insert(key.clone(), None);
                            }
                        }
                        if dirty {
                            self.reset_dirty();
                        }
                        return Ok((code, started.elapsed(), String::new()));
                    }
                    // Invalid JSON line: treat as worker crash and verify.
                    let code = self.reap_unexpected_exit();
                    if let Some(code) = code
                        && code != 0
                    {
                        return Ok((code, started.elapsed(), String::new()));
                    }
                    return engine::execute(view, root, cwd, command, site, timeout);
                }
                WaitResult::Event(ReaderEvent::Eof | ReaderEvent::Error) => {
                    let code = self.reap_unexpected_exit();
                    if let Some(code) = code
                        && code != 0
                    {
                        return Ok((code, started.elapsed(), String::new()));
                    }
                    return engine::execute(view, root, cwd, command, site, timeout);
                }
            }
        }
        engine::execute(view, root, cwd, command, site, timeout)
    }

    #[allow(clippy::too_many_arguments)]
    fn discover_deps_once(
        &mut self,
        view: &View,
        root: &Path,
        cwd: &Path,
        display: &str,
        key: &WorkerKey,
        shared: &SharedDeps,
        timeout: Option<Duration>,
    ) -> Result<(), Failure> {
        let _guard = shared
            .discovery_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if shared.get(key).is_some() {
            return Ok(());
        }
        if !self.ensure_ready(view, root, cwd, display, key.clone())? {
            shared.insert(key.clone(), None);
            return Ok(());
        }
        self.sync_mutation(view, root, None)?;
        let send_ok =
            self.worker
                .as_mut()
                .expect("worker ready")
                .send_request(&[], false, None, true, None);
        if send_ok.is_err() {
            self.reset_dirty();
            shared.insert(key.clone(), None);
            return Ok(());
        }
        let event = {
            let worker = self.worker.as_ref().expect("worker ready");
            recv_event(&worker.rx, timeout)
        };
        match event {
            WaitResult::Interrupted => {
                self.reset_dirty();
                Err(Failure::Interrupted)
            }
            WaitResult::Timeout | WaitResult::Event(ReaderEvent::Eof | ReaderEvent::Error) => {
                self.reset_dirty();
                shared.insert(key.clone(), None);
                Ok(())
            }
            WaitResult::Event(ReaderEvent::Line(payload)) => {
                if let Some((code, dirty, deps)) = parse_verdict(&payload) {
                    if code == 0 && !dirty {
                        shared.insert(key.clone(), deps.map(Arc::new));
                    } else {
                        shared.insert(key.clone(), None);
                    }
                    if dirty {
                        self.reset_dirty();
                    }
                } else {
                    self.reset_dirty();
                    shared.insert(key.clone(), None);
                }
                Ok(())
            }
        }
    }

    fn reap_unexpected_exit(&mut self) -> Option<i32> {
        let code = self
            .worker
            .as_mut()
            .and_then(|worker| worker.child.wait_exit_code(EXIT_WAIT).ok().flatten());
        self.reset_dirty();
        code
    }
}

fn parse_verdict(payload: &str) -> Option<(i32, bool, Option<Value>)> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let code = value.get("code")?.as_i64()? as i32;
    let dirty = value.get("dirty").and_then(Value::as_bool).unwrap_or(false);
    let deps = value.get("deps").filter(|v| v.is_object()).cloned();
    Some((code, dirty, deps))
}

struct SharedDeps {
    cache: Mutex<HashMap<WorkerKey, Option<Arc<Value>>>>,
    discovery_lock: Mutex<()>,
}

impl SharedDeps {
    fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
            discovery_lock: Mutex::new(()),
        }
    }

    fn get(&self, key: &WorkerKey) -> Option<Option<Arc<Value>>> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .cloned()
    }

    fn get_ready(&self, key: &WorkerKey) -> Option<Arc<Value>> {
        self.get(key).flatten()
    }

    fn insert(&self, key: WorkerKey, value: Option<Arc<Value>>) {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, value);
    }
}

pub(crate) struct LuaWorkerPool {
    slots: Vec<(PathBuf, Mutex<LuaSlotWorker>)>,
    deps: SharedDeps,
}

impl LuaWorkerPool {
    pub(crate) fn new(workers: &Workers) -> Self {
        let slots = (0..workers.len())
            .map(|index| {
                let directory = workers.view(index).directory;
                (directory, Mutex::new(LuaSlotWorker::new()))
            })
            .collect();
        Self {
            slots,
            deps: SharedDeps::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_slot(
        &self,
        slot: usize,
        view: &View,
        root: &Path,
        cwd: &Path,
        command: &Command,
        site: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<(i32, Duration, String), Failure> {
        if let Some((_, worker)) = self.slots.get(slot % self.slots.len()) {
            let mut guard = worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.run_with_deps(view, root, cwd, command, site, timeout, Some(&self.deps))
        } else {
            engine::execute(view, root, cwd, command, site, timeout)
        }
    }

    pub(crate) fn run_view(
        &self,
        view: &View,
        root: &Path,
        cwd: &Path,
        command: &Command,
        site: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<(i32, Duration, String), Failure> {
        if let Some((_, worker)) = self.slots.iter().find(|(dir, _)| dir == &view.directory) {
            let mut guard = worker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.run_with_deps(view, root, cwd, command, site, timeout, Some(&self.deps))
        } else {
            engine::execute(view, root, cwd, command, site, timeout)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lua;
    use quality_core::runners::lua as lua_runner;
    use std::collections::BTreeMap;

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    fn fixture_project() -> (scratch::Root, PathBuf) {
        let root = scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let project = root.path().join("project");
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutate/lua/project"),
            &project,
        );
        (root, project)
    }

    fn skip(reason: &str) {
        if std::env::var_os("MUTATOR_REQUIRE_TOOLCHAINS").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            panic!("required mutation toolchain unavailable: {reason}");
        }
        let _ = std::io::stderr().write_all(
            format!("SKIP: {reason}; set MUTATOR_REQUIRE_TOOLCHAINS=1 to make this a failure\n")
                .as_bytes(),
        );
    }

    fn lua_ready() -> bool {
        let Some(interpreter) = lua_runner::interpreter() else {
            skip("Lua 5.4 is not installed");
            return false;
        };
        if let Err(reason) = lua_runner::require_cluacov(&interpreter) {
            skip(&reason.0);
            return false;
        }
        true
    }

    fn parse_outcomes(snapshot: &str) -> BTreeMap<String, String> {
        const OPEN: &str = ":outcomes {";
        let start = snapshot
            .find(OPEN)
            .expect("a snapshot carries an :outcomes map")
            + OPEN.len();
        let rest = &snapshot[start..];
        let end = rest.find('}').expect("the :outcomes map closes");
        let mut found = BTreeMap::new();
        let mut pieces = rest[..end].split('"');
        let _ = pieces.next();
        while let Some(key) = pieces.next() {
            let verdict = pieces.next().unwrap_or_default().trim();
            found.insert(key.to_string(), verdict.trim_start_matches(':').to_string());
        }
        found
    }

    fn snapshot_outcomes(root: &Path) -> BTreeMap<String, BTreeMap<String, String>> {
        let mut out = BTreeMap::new();
        let dir = root.join(".metrics/mutate");
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "edn") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let text = fs::read_to_string(&path).unwrap();
                out.insert(name, parse_outcomes(&text));
            }
        }
        out
    }

    #[test]
    fn parse_command_recognizes_standard_busted_plan() {
        let base = Command::Argv(vec![
            "lua.exe".into(),
            "-e".into(),
            "pcall(require, 'luarocks.loader'); require('busted.runner')({standalone = false}); os.exit(0)".into(),
            "--".into(),
            "busted".into(),
            "--ignore-lua".into(),
            "--run".into(),
            "first".into(),
            "--no-keep-going".into(),
            "spec/add_spec.lua".into(),
            "spec/double unit_spec.lua".into(),
        ]);
        let parsed = parse_command(&base).expect("standard busted argv parses");
        assert_eq!(parsed.interpreter, "lua.exe");
        assert_eq!(parsed.busted_task.as_deref(), Some("first"));
        assert!(!parsed.keep_going);
        assert_eq!(
            parsed.specs,
            vec!["spec/add_spec.lua", "spec/double unit_spec.lua"]
        );
    }

    #[test]
    fn parse_command_rejects_shell_and_unknown_flags() {
        assert!(parse_command(&Command::Shell("busted".into())).is_none());
        let with_coverage = Command::Argv(vec![
            "lua.exe".into(),
            "-e".into(),
            "require('busted.runner')({standalone = false})".into(),
            "--".into(),
            "busted".into(),
            "--ignore-lua".into(),
            "-c".into(),
        ]);
        assert!(parse_command(&with_coverage).is_none());
    }

    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn unwrap_run(result: Result<(i32, Duration, String), Failure>) -> (i32, Duration, String) {
        result.unwrap_or_else(|error| panic!("worker run failed: {error}"))
    }

    #[test]
    fn persistent_worker_matches_single_shot_outcomes_on_lua_fixture() {
        if !lua_ready() {
            return;
        }
        let _guard = env_lock();
        for extra in [&[][..], &["--select-specs"][..]] {
            let (_root_a, project_a) = fixture_project();
            let (_root_b, project_b) = fixture_project();
            let args = |root: &Path| -> Vec<OsString> {
                let mut out: Vec<OsString> = vec![
                    "--root".into(),
                    root.as_os_str().to_os_string(),
                    "--max-workers".into(),
                    "2".into(),
                    "--timeout-factor".into(),
                    "20".into(),
                    "--mutate-all".into(),
                ];
                for flag in extra {
                    out.push((*flag).into());
                }
                out.extend([
                    "src/calc.lua".into(),
                    "src/odd name.lua".into(),
                    "nested/lib/mathx.lua".into(),
                ]);
                out
            };

            // Run with persistent worker enabled (default).
            unsafe { std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT") };
            let code_persistent =
                crate::run_with_clock(&args(&project_a), || "2026-01-01T00:00:00Z".into());

            // Run with persistent worker disabled (single-shot fallback).
            unsafe { std::env::set_var("MUTATOR_LUA_NO_PERSISTENT", "1") };
            let code_single =
                crate::run_with_clock(&args(&project_b), || "2026-01-01T00:00:00Z".into());
            unsafe { std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT") };

            assert_eq!(
                code_persistent, code_single,
                "exit codes must match for flags {extra:?}"
            );
            let outcomes_persistent = snapshot_outcomes(&project_a);
            let outcomes_single = snapshot_outcomes(&project_b);
            assert!(
                !outcomes_persistent.is_empty(),
                "expected snapshots to be published for flags {extra:?}"
            );
            assert_eq!(
                outcomes_persistent, outcomes_single,
                "persistent worker outcomes must match single-shot outcomes for flags {extra:?}"
            );
        }
    }

    fn run_worker(
        worker: &mut LuaSlotWorker,
        view: &View,
        project: &Path,
        command: &Command,
        mutant: Option<(&Path, &str)>,
        timeout: Duration,
    ) -> (i32, Duration) {
        let (code, elapsed, _) = unwrap_run(worker.run_with_deps(
            view,
            project,
            project,
            command,
            mutant,
            Some(timeout),
            None,
        ));
        (code, elapsed)
    }

    fn lua_command(project: &Path) -> Command {
        let mut argv = lua::plan(project, None);
        argv.push("--no-keep-going".into());
        Command::Argv(argv)
    }

    #[test]
    fn worker_handles_timeout_dirty_write_exit_and_syntax_error() {
        if !lua_ready() {
            return;
        }
        let _guard = env_lock();
        unsafe { std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT") };
        let (_root, project) = fixture_project();
        fs::write(
            project.join("spec/a_clean_spec.lua"),
            "describe('cleanliness', function()\n  it('has no leftover artifact', function()\n    local f = io.open('stray_artifact.txt', 'r')\n    if f then f:close() end\n    assert.is_nil(f)\n  end)\nend)\n",
        )
        .unwrap();
        let view = View::new(&project).unwrap();
        let mut worker = LuaSlotWorker::new();
        let command = lua_command(&project);
        let calc = project.join("src/calc.lua");
        let ten = Duration::from_secs(10);

        // Warm baseline passes.
        assert_eq!(
            run_worker(&mut worker, &view, &project, &command, None, ten).0,
            0
        );

        // Syntax error kills mutant while keeping the worker warm.
        let broken = "local M = {\nfunction M.add(x) return x +* 1 end\n";
        assert_ne!(
            run_worker(
                &mut worker,
                &view,
                &project,
                &command,
                Some((&calc, broken)),
                ten
            )
            .0,
            0
        );
        assert!(!worker.slot_dirty && worker.worker.is_some());
        assert_eq!(
            run_worker(&mut worker, &view, &project, &command, None, ten).0,
            0
        );

        // Infinite loop times out with 124, marks slot dirty, and recovers on pristine run.
        let loop_src = "local M = {}\nfunction M.add(x) while true do end end\nfunction M.double(x) return x * 2 end\nreturn M\n";
        let (code, elapsed) = run_worker(
            &mut worker,
            &view,
            &project,
            &command,
            Some((&calc, loop_src)),
            Duration::from_millis(300),
        );
        assert_eq!(code, 124);
        assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
        assert!(worker.slot_dirty);
        assert_eq!(
            run_worker(&mut worker, &view, &project, &command, None, ten).0,
            0
        );

        // Dirty file write marks slot dirty and is wiped before the next pristine run.
        let writer = "local M = {}\nfunction M.add(x)\n  local f = assert(io.open('stray_artifact.txt', 'w'))\n  f:write('dirty'); f:close()\n  return x + 1\nend\nfunction M.double(x) return x * 2 end\nreturn M\n";
        assert_eq!(
            run_worker(
                &mut worker,
                &view,
                &project,
                &command,
                Some((&calc, writer)),
                ten
            )
            .0,
            0
        );
        assert!(worker.slot_dirty);
        assert_eq!(
            run_worker(&mut worker, &view, &project, &command, None, ten).0,
            0
        );

        // os.exit(1) kills mutant, marks slot dirty, and recovers cleanly.
        let exit_src = "local M = {}\nfunction M.add(x) os.exit(1) end\nfunction M.double(x) return x * 2 end\nreturn M\n";
        assert_eq!(
            run_worker(
                &mut worker,
                &view,
                &project,
                &command,
                Some((&calc, exit_src)),
                ten
            )
            .0,
            1
        );
        assert!(worker.slot_dirty);
        assert_eq!(
            run_worker(&mut worker, &view, &project, &command, None, ten).0,
            0
        );
    }

    #[test]
    fn dep_pruning_matches_unpruned_and_fallback_outcomes_on_multi_module_project() {
        if !lua_ready() {
            return;
        }
        let _guard = env_lock();
        let make_project = || {
            let root = scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
            let project = root.path().join("multi");
            fs::create_dir_all(project.join("src/app")).unwrap();
            fs::create_dir_all(project.join("spec")).unwrap();
            fs::write(
                project.join(".busted"),
                "return {\n  default = {\n    ROOT = {'spec'},\n    lpath = 'src/?.lua;src/?/init.lua',\n  },\n}\n",
            )
            .unwrap();
            for i in 1..=6 {
                fs::write(
                    project.join(format!("src/app/m{i}.lua")),
                    format!(
                        "local M = {{}}\nfunction M.f(x)\n  if x > {i} then return x + 1 end\n  return x - 1\nend\nreturn M\n"
                    ),
                )
                .unwrap();
                fs::write(
                    project.join(format!("spec/m{i}_spec.lua")),
                    format!(
                        "local m = require('app.m{i}')\ndescribe('m{i}', function()\n  it('works', function()\n    assert.are.equal({}, m.f({}))\n    assert.are.equal({}, m.f({}))\n  end)\nend)\n",
                        i + 2,
                        i + 1,
                        i - 2,
                        i - 1,
                    ),
                )
                .unwrap();
            }
            (root, project)
        };

        let run_mode = |no_persistent: bool, no_dep_prune: bool| {
            let (_root, project) = make_project();
            unsafe {
                if no_persistent {
                    std::env::set_var("MUTATOR_LUA_NO_PERSISTENT", "1");
                } else {
                    std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT");
                }
                if no_dep_prune {
                    std::env::set_var("MUTATOR_LUA_NO_DEP_PRUNE", "1");
                } else {
                    std::env::remove_var("MUTATOR_LUA_NO_DEP_PRUNE");
                }
            }
            let args: Vec<OsString> = vec![
                "--root".into(),
                project.as_os_str().to_os_string(),
                "--max-workers".into(),
                "2".into(),
                "--timeout-factor".into(),
                "20".into(),
                "--mutate-all".into(),
                "src/app/m1.lua".into(),
                "src/app/m2.lua".into(),
            ];
            let code = crate::run_with_clock(&args, || "2026-01-01T00:00:00Z".into());
            let o1 = parse_outcomes(
                &fs::read_to_string(project.join(".metrics/mutate/app.m1.edn")).unwrap(),
            );
            let o2 = parse_outcomes(
                &fs::read_to_string(project.join(".metrics/mutate/app.m2.edn")).unwrap(),
            );
            (code, o1, o2)
        };

        let pruned = run_mode(false, false);
        let unpruned = run_mode(false, true);
        let fallback = run_mode(true, true);
        unsafe {
            std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT");
            std::env::remove_var("MUTATOR_LUA_NO_DEP_PRUNE");
        }
        assert_eq!(
            pruned, unpruned,
            "dep-pruned must match unpruned persistent"
        );
        assert_eq!(
            pruned, fallback,
            "dep-pruned must match single-shot fallback"
        );
    }

    #[test]
    fn dep_pruning_soundness_covers_dynamic_reads_and_helpers() {
        if !lua_ready() {
            return;
        }
        let _guard = env_lock();
        unsafe {
            std::env::remove_var("MUTATOR_LUA_NO_PERSISTENT");
            std::env::remove_var("MUTATOR_LUA_NO_DEP_PRUNE");
        }
        let root = scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let ten = Duration::from_secs(10);

        // 1. dofile, io.open, and lfs.dir stay sound under dep pruning.
        let project = root.path().join("sound");
        fs::create_dir_all(project.join("src")).unwrap();
        fs::create_dir_all(project.join("spec")).unwrap();
        fs::write(
            project.join(".busted"),
            "return { default = { ROOT = {'spec'}, lpath = 'src/?.lua' } }\n",
        )
        .unwrap();
        for (f, c) in [
            ("src/a.lua", "return { v = 1 }\n"),
            ("src/b.lua", "return { v = 2 }\n"),
            ("src/c.lua", "return { v = 3 }\n"),
            (
                "spec/dofile_spec.lua",
                "describe('dofile', function() it('loads a', function() assert.are.equal(1, dofile('src/a.lua').v) end) end)\n",
            ),
            (
                "spec/read_spec.lua",
                "describe('read', function() it('reads b', function() local f = assert(io.open('src/b.lua', 'rb')); local t = f:read('*a'); f:close(); assert.is_truthy(t:find('v = 2', 1, true)) end) end)\n",
            ),
            (
                "spec/dir_spec.lua",
                "local lfs = require('lfs'); describe('dir', function() it('scans src', function() local n = 0; for name in lfs.dir('src') do if name:sub(-4) == '.lua' then n = n + 1 end end; assert.are.equal(3, n); assert.are.equal(3, dofile('src/c.lua').v) end) end)\n",
            ),
        ] {
            fs::write(project.join(f), c).unwrap();
        }
        let workers = Workers::new(&project, 1).unwrap();
        let pool = LuaWorkerPool::new(&workers);
        let view = workers.view(0);
        let command = lua_command(&project);
        assert_eq!(
            unwrap_run(pool.run_view(&view, &project, &project, &command, None, Some(ten))).0,
            0
        );
        for file in ["src/a.lua", "src/b.lua", "src/c.lua"] {
            let mutant = project.join(file);
            assert_ne!(
                unwrap_run(pool.run_view(
                    &view,
                    &project,
                    &project,
                    &command,
                    Some((&mutant, "return { v = 99 }\n")),
                    Some(ten)
                ))
                .0,
                0,
                "{file} must not be pruned"
            );
        }

        let parsed = parse_command(&command).expect("the fixture command parses");
        let key = WorkerKey {
            cwd: project.clone(),
            interpreter: parsed.interpreter,
            env_overrides: parsed.env_overrides,
            busted_task: parsed.busted_task,
        };
        assert!(
            pool.deps.get(&key).is_some(),
            "the mutation runs must populate the shared dependency cache"
        );
        let mut slot = pool.slots[0]
            .1
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.stop_worker();
        slot.discover_deps_once(
            &view,
            &project,
            &project,
            "cached dependency discovery",
            &key,
            &pool.deps,
            Some(ten),
        )
        .unwrap_or_else(|error| panic!("cached dependency discovery failed: {error}"));
        assert!(
            slot.worker.is_none(),
            "cached dependency discovery must not restart the worker"
        );

        // 2. Helper loading a target keeps all specs running.
        let helper_proj = root.path().join("helper");
        fs::create_dir_all(helper_proj.join("src")).unwrap();
        fs::create_dir_all(helper_proj.join("spec")).unwrap();
        for (f, c) in [
            (
                ".busted",
                "return { default = { ROOT = {'spec'}, lpath = 'src/?.lua', helper = 'spec/helper.lua' } }\n",
            ),
            ("src/shared.lua", "return { ok = true }\n"),
            ("spec/helper.lua", "_G.SHARED_OK = require('shared').ok\n"),
            (
                "spec/check_spec.lua",
                "describe('check', function() it('sees helper', function() assert.is_true(_G.SHARED_OK) end) end)\n",
            ),
        ] {
            fs::write(helper_proj.join(f), c).unwrap();
        }
        let workers = Workers::new(&helper_proj, 1).unwrap();
        let pool = LuaWorkerPool::new(&workers);
        let view = workers.view(0);
        let command = lua_command(&helper_proj);
        assert_eq!(
            unwrap_run(pool.run_view(&view, &helper_proj, &helper_proj, &command, None, Some(ten)))
                .0,
            0
        );
        assert_ne!(
            unwrap_run(pool.run_view(
                &view,
                &helper_proj,
                &helper_proj,
                &command,
                Some((
                    &helper_proj.join("src/shared.lua"),
                    "return { ok = false }\n"
                )),
                Some(ten)
            ))
            .0,
            0
        );
    }
}
