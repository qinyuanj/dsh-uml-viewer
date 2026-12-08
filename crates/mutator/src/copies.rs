use crate::{
    build_cache::BuildCache,
    interrupts,
    scratch::{self, Root},
    slot::{self, Entry},
};
use quality_core::process::{self, Ended, Program};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

#[derive(Debug)]
pub enum Failure {
    Interrupted,
    Unavailable(String),
    Message(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Interrupted => formatter.write_str("interrupted"),
            Failure::Unavailable(message) | Failure::Message(message) => {
                formatter.write_str(message)
            }
        }
    }
}

pub struct Completed {
    pub code: i32,
    pub elapsed: Duration,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outside {
    pub source: PathBuf,
    pub relative: PathBuf,
}

pub fn resolve_outside(root: &Path, requested: &[String]) -> Result<Vec<Outside>, String> {
    let root = quality_core::paths::resolve(root);
    let mut resolved: Vec<Outside> = Vec::new();
    for value in requested {
        let mut relative = PathBuf::new();
        let mut leaves = false;
        for component in Path::new(value).components() {
            match component {
                Component::Normal(name) => relative.push(name),
                Component::CurDir => {}
                Component::ParentDir if relative.pop() => {}
                Component::ParentDir => {
                    if leaves {
                        return Err(format!("--copy accepts at most one leading '..': {value}"));
                    }
                    leaves = true;
                }
                Component::Prefix(_) | Component::RootDir => {
                    return Err(format!(
                        "--copy takes a path relative to the project root, not an absolute path: \
                         {value}"
                    ));
                }
            }
        }
        if !leaves {
            return Err(format!(
                "--copy path is inside the project root, where the copy already has it: {value}"
            ));
        }
        if relative.as_os_str().is_empty() {
            return Err(format!(
                "--copy path names the project's parent directory itself, not a path in it: {value}"
            ));
        }
        if let Some(first) = relative.components().next()
            && let Component::Normal(name) = first
            && slot::is_reserved(name)
        {
            return Err(format!(
                "--copy path is in a name copy isolation reserves for its slot: {value}"
            ));
        }
        let source = quality_core::paths::resolve(&root.join(value));
        if source.starts_with(&root) {
            return Err(format!(
                "--copy path resolves back inside the project root: {value}"
            ));
        }
        match fs::metadata(&source) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(format!("--copy path does not exist: {value}"));
            }
            Err(error) => {
                return Err(format!("--copy path cannot be read ({error}): {value}"));
            }
            Ok(metadata) if metadata.is_dir() || metadata.is_file() => {}
            Ok(_) => {
                return Err(format!("--copy path is not a file or directory: {value}"));
            }
        }
        if resolved
            .iter()
            .any(|existing| existing.relative == relative)
        {
            continue;
        }
        resolved.push(Outside { source, relative });
    }
    Ok(resolved)
}

pub struct View {
    pub directory: PathBuf,
    lua_scratch: PathBuf,
    _root: Option<Root>,
    command_slot: Option<PathBuf>,
    build: Option<BuildCache>,
}

impl View {
    pub fn new(root: &Path) -> io::Result<Self> {
        let scratch = Root::new(root)?;
        let directory = scratch.path().to_path_buf();
        let lua_scratch = directory.join(Entry::LuaScratch.name());
        Ok(Self {
            directory,
            lua_scratch,
            _root: Some(scratch),
            command_slot: None,
            build: None,
        })
    }

    pub fn lua_collection(root: &Path) -> io::Result<Self> {
        let mut view = Self::new(root)?;
        let command_slot = view.directory.join("slot");
        scratch::private_directory(&command_slot)?;
        view.command_slot = Some(command_slot);
        Ok(view)
    }

    fn slot(&self) -> Slot {
        Slot::reused(self.command_slot.as_deref().unwrap_or(&self.directory))
            .with_build(self.build.clone())
    }

    pub fn with_build(mut self, build: BuildCache) -> Self {
        self.build = Some(build);
        self
    }

    pub fn build(&self) -> Option<&BuildCache> {
        self.build.as_ref()
    }

    pub fn lua_coverage_scratch(&self) -> &Path {
        &self.lua_scratch
    }

    pub fn reused(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
            lua_scratch: directory.join(Entry::LuaScratch.name()),
            _root: None,
            command_slot: None,
            build: None,
        }
    }

    pub fn run(
        &self,
        root: &Path,
        cwd: &Path,
        command: &str,
        mutation: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<Completed, Failure> {
        self.slot().run(root, cwd, command, mutation, timeout)
    }

    pub fn run_argv(
        &self,
        root: &Path,
        cwd: &Path,
        argv: &[String],
        mutation: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<Completed, Failure> {
        self.slot().run_argv(root, cwd, argv, mutation, timeout)
    }
}

pub fn level() -> &'static str {
    "copy"
}

pub fn report_path(view: &View, relative: &Path) -> PathBuf {
    view.slot().project_root().join(relative)
}

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

const HIDDEN: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".idea",
    ".venv",
    "venv",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    ".metrics",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".clj-kondo",
    ".gradle",
    ".uml-viewer",
    ".toolcache",
];

const DEPENDENCIES: &[&str] = &["node_modules"];

const REDIRECTED: &[(&str, Entry, &str)] = &[
    ("HOME", Entry::Home, ""),
    ("USERPROFILE", Entry::Home, ""),
    ("TEMP", Entry::Temp, ""),
    ("TMP", Entry::Temp, ""),
    ("TMPDIR", Entry::Temp, ""),
    ("APPDATA", Entry::AppData, "Roaming"),
    ("LOCALAPPDATA", Entry::AppData, "Local"),
];

pub fn describe() -> &'static str {
    "copy (a fresh copy of the project per command)"
}

pub fn remember_outside(root: &Path, outside: &[Outside]) {
    let mut registered = registry();
    if outside.is_empty() {
        registered.remove(root);
    } else {
        registered.insert(root.to_path_buf(), outside.to_vec());
    }
}

pub fn outside(root: &Path) -> Vec<Outside> {
    registry().get(root).cloned().unwrap_or_default()
}

fn registry() -> MutexGuard<'static, BTreeMap<PathBuf, Vec<Outside>>> {
    static OUTSIDE: OnceLock<Mutex<BTreeMap<PathBuf, Vec<Outside>>>> = OnceLock::new();
    OUTSIDE
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct Slot {
    directory: PathBuf,
    build: Option<BuildCache>,
}
impl Slot {
    pub fn reused(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
            build: None,
        }
    }

    pub fn with_build(mut self, build: Option<BuildCache>) -> Self {
        self.build = build;
        self
    }
    fn beside(&self) -> PathBuf {
        self.directory.join("beside")
    }

    fn entry(&self, entry: Entry) -> PathBuf {
        self.beside().join(entry.name())
    }

    fn redirected(&self, entry: Entry, folder: &str) -> PathBuf {
        match folder {
            "" => self.entry(entry),
            folder => self.entry(entry).join(folder),
        }
    }

    fn project(&self) -> PathBuf {
        self.entry(Entry::Project)
    }
    fn home(&self) -> PathBuf {
        self.entry(Entry::Home)
    }
    fn mark(&self) -> PathBuf {
        self.entry(Entry::Mutation)
    }

    fn copy(&self, root: &Path, command: &str, mutation: Option<(&Path, &str)>) -> io::Result<()> {
        let exclusions = Exclusions::project(root, command);
        let project = self.project();
        let mut beside_kept = false;
        let mut project_reused = false;
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let keep = !beside_kept
                && entry.file_name().eq_ignore_ascii_case("beside")
                && matches!(entry_kind(&entry), Ok(EntryKind::Dir));
            if keep {
                beside_kept = true;
            } else {
                scratch::remove_patiently(&entry.path())?;
            }
        }
        if beside_kept {
            let mut to_remove = Vec::new();
            for entry in fs::read_dir(self.beside())? {
                let entry = entry?;
                let keep = !project_reused
                    && entry
                        .file_name()
                        .eq_ignore_ascii_case(Entry::Project.name())
                    && matches!(entry_kind(&entry), Ok(EntryKind::Dir));
                if keep {
                    project_reused = true;
                } else {
                    to_remove.push(entry.path());
                }
            }
            for path in to_remove {
                scratch::remove_patiently(&path)?;
            }
        } else {
            scratch::private_directory(&self.beside())?;
        }
        #[cfg(unix)]
        let synced_ctime = file_ctime(&self.directory.join("synced"));
        if project_reused {
            let force_restore = self
                .build
                .as_ref()
                .and_then(|build| build.previous())
                .map(|relative| project.join(relative));
            #[cfg(windows)]
            sync_tree(root, &project, &exclusions, force_restore.as_deref())?;
            #[cfg(unix)]
            sync_tree(
                root,
                &project,
                &exclusions,
                force_restore.as_deref(),
                synced_ctime,
            )?;
        } else {
            scratch::private_directory(&project)?;
            copy_tree_with_mode(root, &project, &exclusions, true)?;
        }
        #[cfg(unix)]
        let _ = fs::write(self.directory.join("synced"), b"");
        for outside in outside(root) {
            self.place(&outside)?;
        }
        for (_, entry, folder) in REDIRECTED {
            fs::create_dir_all(self.redirected(*entry, folder))?;
        }
        let mark = self.mark();
        scratch::force_remove(&mark)?;
        if let Some(build) = &self.build {
            build.force_previous(&project)?;
        }
        if let Some((path, source)) = mutation {
            scratch::private_file(&mark)?.write_all(source.as_bytes())?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| io::Error::other("the mutated source is outside the project root"))?;
            fs::write(project.join(relative), source)?;
            if let Some(build) = &self.build {
                build.remember(relative)?;
            }
        }
        Ok(())
    }

    fn cwd(&self, root: &Path, cwd: &Path) -> io::Result<PathBuf> {
        let relative = cwd
            .strip_prefix(root)
            .map_err(|_| io::Error::other("the command's directory is outside the project"))?;
        Ok(self.project().join(relative))
    }

    fn place(&self, outside: &Outside) -> io::Result<()> {
        let source = &outside.source;
        let destination = self.beside().join(&outside.relative);
        let target = format!("{} beside the copy", source.display());
        if fs::metadata(source)
            .map_err(|error| cannot_place(&target, error))?
            .is_dir()
        {
            fs::create_dir_all(&destination).map_err(|error| cannot_place(&target, error))?;
            copy_tree(source, &destination, &Exclusions::none())
                .map_err(|error| cannot_place(&target, error))?;
        } else {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|error| cannot_place(&target, error))?;
            }
            fs::copy(source, &destination).map_err(|error| cannot_place(&target, error))?;
        }
        Ok(())
    }

    pub fn run(
        &self,
        root: &Path,
        cwd: &Path,
        command: &str,
        mutation: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<Completed, Failure> {
        self.run_program(&Program::Shell(command), root, cwd, mutation, timeout)
    }

    pub fn run_argv(
        &self,
        root: &Path,
        cwd: &Path,
        argv: &[String],
        mutation: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<Completed, Failure> {
        self.run_program(&Program::Argv(argv), root, cwd, mutation, timeout)
    }

    fn build_environment(&self, command: &str) -> Result<Vec<(OsString, OsString)>, Failure> {
        let home = self.home();
        let mut environment: Vec<(OsString, OsString)> = REDIRECTED
            .iter()
            .map(|(name, entry, folder)| {
                (
                    OsString::from(name),
                    self.redirected(*entry, folder).into_os_string(),
                )
            })
            .collect();
        let copy = self.project();
        let target = match &self.build {
            Some(build) => build.directory().to_path_buf(),
            None => copy.join("target/mutator-build"),
        };
        environment.push(("CARGO_TARGET_DIR".into(), target.into_os_string()));
        if self.build.is_some() && is_cargo_test_command(command) {
            environment.push(("CARGO_INCREMENTAL".into(), "1".into()));
        }
        if std::env::var_os("CARGO_HOME").is_none() {
            let default = quality_core::paths::home().join(".cargo");
            if default.is_dir() {
                environment.push(("CARGO_HOME".into(), default.into_os_string()));
            }
        }
        if std::env::var_os("RUSTUP_HOME").is_none() {
            let default = quality_core::paths::home().join(".rustup");
            if default.is_dir() {
                environment.push(("RUSTUP_HOME".into(), default.into_os_string()));
            }
        }
        if command.contains("mvn") || command.contains("clj") || command.contains("clojure") {
            let jvm_home = home.join("home");
            let repository = quality_core::paths::home().join(".m2");
            if repository.is_dir() {
                let destination = jvm_home.join(".m2");
                fs::create_dir_all(&destination).map_err(message)?;
                copy_tree(&repository, &destination, &Exclusions::none()).map_err(message)?;
            }
            let previous = std::env::var("JAVA_TOOL_OPTIONS").unwrap_or_default();
            environment.push((
                "JAVA_TOOL_OPTIONS".into(),
                format!("{previous} -Duser.home=\"{}\"", jvm_home.display()).into(),
            ));
        }
        environment.push(("MUTATOR_VIEW".into(), self.beside().into_os_string()));
        Ok(environment)
    }

    pub(crate) fn prepare_pristine(
        &self,
        root: &Path,
        cwd: &Path,
        command: &str,
    ) -> Result<PreparedSlot, Failure> {
        self.copy(root, command, None).map_err(copy_failure)?;
        let cwd = self
            .cwd(root, cwd)
            .map_err(|error| Failure::Message(error.to_string()))?;
        let output_path = self.entry(Entry::Output);
        let environment = self.build_environment(command)?;
        Ok(PreparedSlot {
            beside: self.beside(),
            cwd,
            environment,
            output_path,
        })
    }

    pub(crate) fn apply_file_mutation(
        &self,
        root: &Path,
        file: &Path,
        source: &str,
    ) -> io::Result<()> {
        let relative = relative_in_root(root, file)?;
        let mark = self.mark();
        if !mark.is_file() {
            scratch::private_file(&mark)?.write_all(b"1")?;
        }
        let target = self.project().join(&relative);
        if let Err(error) = fs::write(&target, source) {
            if error.kind() == io::ErrorKind::PermissionDenied {
                clear_file_attribute(&target, FILE_ATTRIBUTE_READONLY);
                fs::write(&target, source)?;
            } else {
                return Err(error);
            }
        }
        if let Some(build) = &self.build {
            build.remember(&relative)?;
        }
        Ok(())
    }

    pub(crate) fn restore_file(&self, root: &Path, file: &Path) -> io::Result<()> {
        let relative = relative_in_root(root, file)?;
        scratch::force_remove(&self.mark())?;
        let source = root.join(&relative);
        let target = self.project().join(&relative);
        if let Err(error) = copy_file(&source, &target, true) {
            if error.kind() == io::ErrorKind::PermissionDenied {
                clear_file_attribute(&target, FILE_ATTRIBUTE_READONLY);
                copy_file(&source, &target, true)?;
            } else {
                return Err(error);
            }
        }
        Ok(())
    }

    fn run_program(
        &self,
        program: &Program,
        root: &Path,
        cwd: &Path,
        mutation: Option<(&Path, &str)>,
        timeout: Option<Duration>,
    ) -> Result<Completed, Failure> {
        let command = program.display();
        self.copy(root, &command, mutation).map_err(copy_failure)?;
        let cwd = self
            .cwd(root, cwd)
            .map_err(|error| Failure::Message(error.to_string()))?;
        let output_path = self.entry(Entry::Output);
        scratch::force_remove(&output_path).map_err(message)?;
        let output = scratch::private_file(&output_path).map_err(message)?;
        let environment = self.build_environment(&command)?;
        let started = Instant::now();
        let running = process::start_supervised_with_env_removals(
            program,
            &cwd,
            &environment,
            &crate::child_env::inherited_removals(),
            &output,
        )
        .map_err(message)?;
        drop(output);
        let code = match process::supervise(running, timeout, || interrupts::pending().is_some())
            .map_err(message)?
        {
            Ended::Exited(code) => code,
            Ended::Timeout => 124,
            Ended::Stopped => return Err(Failure::Interrupted),
        };
        Ok(Completed {
            code,
            elapsed: started.elapsed(),
            output: fs::read_to_string(output_path).unwrap_or_default(),
        })
    }
}

pub(crate) struct PreparedSlot {
    pub beside: PathBuf,
    pub cwd: PathBuf,
    pub environment: Vec<(OsString, OsString)>,
    pub output_path: PathBuf,
}

fn relative_in_root(root: &Path, file: &Path) -> io::Result<PathBuf> {
    if let Ok(relative) = file.strip_prefix(root) {
        return Ok(relative.to_path_buf());
    }
    let resolved_root = quality_core::paths::resolve(root);
    let resolved_file = quality_core::paths::resolve(file);
    resolved_file
        .strip_prefix(&resolved_root)
        .map(Path::to_path_buf)
        .map_err(|_| io::Error::other("the mutated source is outside the project root"))
}

impl Slot {
    pub fn project_root(&self) -> PathBuf {
        self.project()
    }
}

fn message(error: io::Error) -> Failure {
    Failure::Message(error.to_string())
}

fn isolation_failure(text: &str) -> bool {
    text.starts_with("Copy isolation cannot")
}

fn copy_failure(error: io::Error) -> Failure {
    let text = error.to_string();
    let text = if isolation_failure(&text) {
        text
    } else {
        format!("Copy isolation cannot prepare the copy: {text}")
    };
    Failure::Unavailable(text)
}

fn cannot_place(target: &str, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Copy isolation cannot place {target}: {error}"),
    )
}

pub(crate) struct Exclusions {
    hidden: HashSet<PathBuf>,
    dependencies: bool,
}

impl Exclusions {
    fn project(root: &Path, command: &str) -> Self {
        let dependencies = !runs_javascript(command);
        let hidden = hidden_paths(root)
            .into_iter()
            .filter(|path| dependencies || !is_dependency(path))
            .collect();
        Self {
            hidden,
            dependencies,
        }
    }

    fn none() -> Self {
        Self {
            hidden: HashSet::new(),
            dependencies: true,
        }
    }

    fn is_excluded(&self, path: &Path, is_real_dir: bool) -> bool {
        self.hidden.contains(path) || (self.dependencies && is_real_dir && is_dependency(path))
    }
}

fn is_cargo_test_command(command: &str) -> bool {
    crate::rust_suite::is_suite(command)
}

fn runs_javascript(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    [
        "npm", "pnpm", "yarn", "bun", "deno", "node ", "node.exe", "vitest", "jest", "mocha",
        "tsx", "tsc",
    ]
    .iter()
    .any(|tool| command.contains(tool))
}

enum EntryKind {
    Link,
    Dir,
    File(fs::Metadata),
    Other,
}

#[cfg(windows)]
fn entry_kind(entry: &fs::DirEntry) -> io::Result<EntryKind> {
    use std::os::windows::fs::MetadataExt;
    let file_type = entry.file_type()?;
    if file_type.is_symlink() {
        return Ok(EntryKind::Link);
    }
    let metadata = entry.metadata()?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Ok(EntryKind::Link);
    }
    if metadata.is_dir() {
        Ok(EntryKind::Dir)
    } else if metadata.is_file() {
        Ok(EntryKind::File(metadata))
    } else {
        Ok(EntryKind::Other)
    }
}

#[cfg(unix)]
fn entry_kind(entry: &fs::DirEntry) -> io::Result<EntryKind> {
    let file_type = entry.file_type()?;
    if file_type.is_symlink() {
        return Ok(EntryKind::Link);
    }
    let metadata = entry.metadata()?;
    if metadata.is_dir() {
        Ok(EntryKind::Dir)
    } else if metadata.is_file() {
        Ok(EntryKind::File(metadata))
    } else {
        Ok(EntryKind::Other)
    }
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn clear_file_attribute(path: &Path, flag: u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileAttributesW(name: *const u16) -> u32;
        fn SetFileAttributesW(name: *const u16, attributes: u32) -> i32;
    }
    let wide = wide_path(path);
    let current = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if current != u32::MAX && current & flag != 0 {
        let updated = current & !flag;
        unsafe { SetFileAttributesW(wide.as_ptr(), if updated == 0 { 0x80 } else { updated }) };
    }
}

#[cfg(unix)]
fn clear_file_attribute(path: &Path, flag: u32) {
    if flag != FILE_ATTRIBUTE_READONLY {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mode = meta.permissions().mode();
        if mode & 0o200 == 0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200));
        }
    }
}

#[cfg(windows)]
fn has_archive_attribute(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & FILE_ATTRIBUTE_ARCHIVE != 0
}

#[cfg(windows)]
fn is_readonly_meta(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & FILE_ATTRIBUTE_READONLY != 0
}

#[cfg(unix)]
fn is_readonly_meta(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o200 == 0
}

fn copy_file(source: &Path, target: &Path, clear_archive: bool) -> io::Result<()> {
    fs::copy(source, target)?;
    if clear_archive {
        clear_file_attribute(target, FILE_ATTRIBUTE_ARCHIVE);
    }
    Ok(())
}

fn copy_link(path: &Path, target: &Path, clear_archive: bool) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(resolved) if resolved.is_dir() => Err(io::Error::other(format!(
            "Copy isolation cannot freeze linked directory: {}",
            path.display()
        ))),
        Ok(resolved) if resolved.is_file() => {
            let source = fs::canonicalize(path).map_err(|_| {
                io::Error::other(format!(
                    "Copy isolation cannot freeze unresolved link: {}",
                    path.display()
                ))
            })?;
            copy_file(&source, target, clear_archive)
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(io::Error::other(format!(
            "Copy isolation cannot freeze unresolved link: {}",
            path.display()
        ))),
    }
}

enum TreeTask {
    Copy(PathBuf, PathBuf),
    Sync(PathBuf, PathBuf),
}

struct TaskQueue {
    tasks: VecDeque<TreeTask>,
    active: usize,
    error: Option<io::Error>,
}

#[cfg(unix)]
fn file_ctime(path: &Path) -> Option<(i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    Some((meta.ctime(), meta.ctime_nsec()))
}

#[cfg(unix)]
fn files_equal(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(unix)]
fn metadata_ctime(meta: &fs::Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (meta.ctime(), meta.ctime_nsec())
}

fn run_tree_tasks(
    initial: TreeTask,
    exclusions: &Exclusions,
    clear_archive: bool,
    force_restore: Option<&Path>,
    #[cfg(unix)] synced_ctime: Option<(i64, i64)>,
) -> io::Result<()> {
    let mut seed = Vec::new();
    process_tree_task(
        initial,
        exclusions,
        clear_archive,
        force_restore,
        #[cfg(unix)]
        synced_ctime,
        &mut seed,
    )?;
    if seed.is_empty() {
        return Ok(());
    }
    let workers = std::thread::available_parallelism()
        .map_or(1, |count| count.get())
        .min(6);
    if workers < 2 || seed.len() < 2 {
        let mut pending: VecDeque<TreeTask> = seed.into();
        while let Some(task) = pending.pop_front() {
            let mut next = Vec::new();
            process_tree_task(
                task,
                exclusions,
                clear_archive,
                force_restore,
                #[cfg(unix)]
                synced_ctime,
                &mut next,
            )?;
            pending.extend(next);
        }
        return Ok(());
    }
    let queue = Mutex::new(TaskQueue {
        tasks: seed.into(),
        active: 0,
        error: None,
    });
    let ready = Condvar::new();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let queue = &queue;
            let ready = &ready;
            scope.spawn(move || {
                loop {
                    let task = {
                        let mut guard = queue
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        loop {
                            if guard.error.is_some() {
                                return;
                            }
                            if let Some(task) = guard.tasks.pop_front() {
                                guard.active += 1;
                                break task;
                            }
                            if guard.active == 0 {
                                ready.notify_all();
                                return;
                            }
                            guard = ready
                                .wait(guard)
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                        }
                    };
                    let mut next = Vec::new();
                    let result = process_tree_task(
                        task,
                        exclusions,
                        clear_archive,
                        force_restore,
                        #[cfg(unix)]
                        synced_ctime,
                        &mut next,
                    );
                    let mut guard = queue
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.active -= 1;
                    match result {
                        Ok(()) => {
                            if guard.error.is_none() {
                                guard.tasks.extend(next);
                            }
                        }
                        Err(error) => {
                            if guard.error.is_none() {
                                guard.error = Some(error);
                            }
                        }
                    }
                    ready.notify_all();
                }
            });
        }
    });
    match queue
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .error
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn process_tree_task(
    task: TreeTask,
    exclusions: &Exclusions,
    clear_archive: bool,
    force_restore: Option<&Path>,
    #[cfg(unix)] synced_ctime: Option<(i64, i64)>,
    next: &mut Vec<TreeTask>,
) -> io::Result<()> {
    match task {
        TreeTask::Copy(source, destination) => {
            copy_dir_entries(&source, &destination, exclusions, clear_archive, next)
        }
        TreeTask::Sync(source, destination) => sync_dir_entries(
            &source,
            &destination,
            exclusions,
            force_restore,
            #[cfg(unix)]
            synced_ctime,
            next,
        ),
    }
}

fn copy_dir_entries(
    source: &Path,
    destination: &Path,
    exclusions: &Exclusions,
    clear_archive: bool,
    next: &mut Vec<TreeTask>,
) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        let kind = entry_kind(&entry)?;
        let is_real_dir = matches!(kind, EntryKind::Dir);
        if exclusions.is_excluded(&path, is_real_dir) {
            fs::create_dir(&target)?;
            continue;
        }
        match kind {
            EntryKind::Link => copy_link(&path, &target, clear_archive)?,
            EntryKind::Dir => {
                fs::create_dir(&target)?;
                next.push(TreeTask::Copy(path, target));
            }
            EntryKind::File(_) => copy_file(&path, &target, clear_archive)?,
            EntryKind::Other => {}
        }
    }
    Ok(())
}

fn fold_name(name: &OsStr) -> OsString {
    match name.to_str() {
        Some(text) => OsString::from(text.to_lowercase()),
        None => name.to_os_string(),
    }
}

fn ensure_empty_dir(path: &Path) -> io::Result<()> {
    for entry in fs::read_dir(path)? {
        scratch::force_remove(&entry?.path())?;
    }
    Ok(())
}

fn sync_dir_entries(
    source: &Path,
    destination: &Path,
    exclusions: &Exclusions,
    force_restore: Option<&Path>,
    #[cfg(unix)] synced_ctime: Option<(i64, i64)>,
    next: &mut Vec<TreeTask>,
) -> io::Result<()> {
    let mut existing: HashMap<OsString, (OsString, PathBuf, EntryKind)> = HashMap::new();
    for entry in fs::read_dir(destination)? {
        let entry = entry?;
        let name = entry.file_name();
        let key = fold_name(&name);
        let kind = entry_kind(&entry)?;
        existing.insert(key, (name, entry.path(), kind));
    }
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let path = entry.path();
        let target = destination.join(&name);
        let kind = entry_kind(&entry)?;
        let is_real_dir = matches!(kind, EntryKind::Dir);
        let matched = match existing.remove(&fold_name(&name)) {
            Some((dst_name, dst_path, dst_kind)) if dst_name == name => Some((dst_path, dst_kind)),
            Some((_, dst_path, _)) => {
                scratch::force_remove(&dst_path)?;
                None
            }
            None => None,
        };
        if exclusions.is_excluded(&path, is_real_dir) {
            match matched {
                Some((dst_path, EntryKind::Dir)) => ensure_empty_dir(&dst_path)?,
                Some((dst_path, _)) => {
                    scratch::force_remove(&dst_path)?;
                    fs::create_dir(&target)?;
                }
                None => fs::create_dir(&target)?,
            }
            continue;
        }
        match kind {
            EntryKind::Link => {
                if let Some((dst_path, _)) = matched {
                    scratch::force_remove(&dst_path)?;
                }
                copy_link(&path, &target, true)?;
            }
            EntryKind::Dir => match matched {
                Some((_, EntryKind::Dir)) => next.push(TreeTask::Sync(path, target)),
                Some((dst_path, _)) => {
                    scratch::force_remove(&dst_path)?;
                    fs::create_dir(&target)?;
                    next.push(TreeTask::Copy(path, target));
                }
                None => {
                    fs::create_dir(&target)?;
                    next.push(TreeTask::Copy(path, target));
                }
            },
            EntryKind::File(src_meta) => match matched {
                Some((dst_path, EntryKind::File(dst_meta))) => {
                    #[cfg(windows)]
                    let unchanged_content = !has_archive_attribute(&dst_meta);
                    #[cfg(unix)]
                    let unchanged_content = synced_ctime
                        .is_some_and(|cutoff| metadata_ctime(&dst_meta) < cutoff)
                        || files_equal(&path, &dst_path);
                    let untouched = force_restore.is_none_or(|forced| forced != target)
                        && dst_meta.len() == src_meta.len()
                        && src_meta
                            .modified()
                            .ok()
                            .zip(dst_meta.modified().ok())
                            .is_some_and(|(a, b)| a == b)
                        && unchanged_content;
                    if !untouched {
                        if is_readonly_meta(&dst_meta) {
                            clear_file_attribute(&dst_path, FILE_ATTRIBUTE_READONLY);
                        }
                        copy_file(&path, &target, true)?;
                    }
                }
                Some((dst_path, _)) => {
                    scratch::force_remove(&dst_path)?;
                    copy_file(&path, &target, true)?;
                }
                None => copy_file(&path, &target, true)?,
            },
            EntryKind::Other => {
                if let Some((dst_path, _)) = matched {
                    scratch::force_remove(&dst_path)?;
                }
            }
        }
    }
    for (_, (_, dst_path, dst_kind)) in existing {
        if let EntryKind::File(meta) = dst_kind
            && is_readonly_meta(&meta)
        {
            clear_file_attribute(&dst_path, FILE_ATTRIBUTE_READONLY);
        }
        scratch::force_remove(&dst_path)?;
    }
    Ok(())
}

fn copy_tree_with_mode(
    source: &Path,
    destination: &Path,
    exclusions: &Exclusions,
    clear_archive: bool,
) -> io::Result<()> {
    run_tree_tasks(
        TreeTask::Copy(source.to_path_buf(), destination.to_path_buf()),
        exclusions,
        clear_archive,
        None,
        #[cfg(unix)]
        None,
    )
}

fn sync_tree(
    source: &Path,
    destination: &Path,
    exclusions: &Exclusions,
    force_restore: Option<&Path>,
    #[cfg(unix)] synced_ctime: Option<(i64, i64)>,
) -> io::Result<()> {
    run_tree_tasks(
        TreeTask::Sync(source.to_path_buf(), destination.to_path_buf()),
        exclusions,
        true,
        force_restore,
        #[cfg(unix)]
        synced_ctime,
    )
}

pub(crate) fn copy_tree(
    source: &Path,
    destination: &Path,
    exclusions: &Exclusions,
) -> io::Result<()> {
    copy_tree_with_mode(source, destination, exclusions, false)
}

pub fn hidden_paths(root: &Path) -> Vec<PathBuf> {
    let mut names: Vec<String> = HIDDEN.iter().map(|name| (*name).to_owned()).collect();
    for name in declared_ignored_directories(root) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .map(|name| root.join(name))
        .filter(|path| path.exists())
        .collect()
}

fn declared_ignored_directories(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for file in ignore_files(root) {
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for line in text.lines() {
            let Some(name) = literal_directory(line) else {
                continue;
            };
            if root.join(&name).is_dir() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn ignore_files(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![root.join(".gitignore")];
    if let Some(directory) = git_directory(root) {
        files.push(directory.join("info").join("exclude"));
    }
    files
}

fn git_directory(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if fs::metadata(&dot).ok()?.is_dir() {
        return Some(dot);
    }
    let named = fs::read_to_string(&dot).ok()?;
    let directory = resolve(root, PathBuf::from(named.strip_prefix("gitdir:")?.trim()));
    match fs::read_to_string(directory.join("commondir")) {
        Ok(common) => Some(resolve(&directory, PathBuf::from(common.trim()))),
        Err(_) => Some(directory),
    }
}

fn resolve(base: &Path, path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn literal_directory(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }
    let name = line.trim_start_matches('/').trim_end_matches('/');
    if name.is_empty() || name.contains('/') || name.contains(['*', '?', '[', ']', '\\']) {
        return None;
    }
    Some(name.to_owned())
}

fn is_dependency(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| DEPENDENCIES.contains(&name))
}

#[cfg(test)]
#[path = "copies_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "isolation_scratch_tests.rs"]
mod scratch_tests;

#[cfg(test)]
#[path = "isolation_outside_tests.rs"]
mod outside_tests;

#[cfg(test)]
mod scratch_survival_tests {
    use super::*;

    fn project() -> (Root, PathBuf) {
        let root = Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let project = root.path().join("project");
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
        (root, project)
    }

    #[test]
    fn collection_scratch_survives_while_plain_slot_wipes_previous_entries() {
        let (_root, project) = project();
        let collection = View::lua_collection(&project).unwrap();
        let kept = collection.lua_coverage_scratch().to_path_buf();
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join("lua_coverage.lua"), "collector bytes").unwrap();
        collection
            .run(&project, &project, "exit 0", None, None)
            .unwrap();
        assert!(kept.join("lua_coverage.lua").is_file());

        let plain = View::new(&project).unwrap();
        let wiped = plain.lua_coverage_scratch().to_path_buf();
        fs::create_dir_all(&wiped).unwrap();
        fs::write(wiped.join("lua_coverage.lua"), "collector bytes").unwrap();
        plain.run(&project, &project, "exit 0", None, None).unwrap();
        assert!(!wiped.exists());
    }
}
