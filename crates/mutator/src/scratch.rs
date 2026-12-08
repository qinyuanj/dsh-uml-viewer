use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn roots() -> MutexGuard<'static, BTreeMap<PathBuf, fs::File>> {
    static ROOTS: OnceLock<Mutex<BTreeMap<PathBuf, fs::File>>> = OnceLock::new();
    ROOTS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct Root {
    directory: PathBuf,
}

impl Root {
    pub fn new(project: &Path) -> io::Result<Self> {
        let temporary = temporary(project)?;
        for _ in 0..16 {
            let directory = temporary.join(format!(
                "mutator-{}-{}-{:016x}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                nonce()
            ));
            match private_directory(&directory) {
                Ok(()) => {
                    return match claim(&directory) {
                        Ok(owner) => {
                            roots().insert(directory.clone(), owner);
                            Ok(Self { directory })
                        }
                        Err(error) => {
                            let _ = force_remove(&directory);
                            Err(error)
                        }
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other(
            "cannot create a private mutation scratch directory",
        ))
    }

    pub fn path(&self) -> &Path {
        &self.directory
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if let Err(error) = discard(&self.directory) {
            eprintln!(
                "Cannot remove mutation scratch {}: {error}",
                self.directory.display()
            );
        }
    }
}

fn claim(directory: &Path) -> io::Result<fs::File> {
    let owner = private_file(&directory.join("owner"))?;
    lock_file(&owner)?;
    Ok(owner)
}

fn discard(directory: &Path) -> io::Result<()> {
    roots().remove(directory);
    remove_patiently(directory)
}

pub fn discard_all() {
    let directories: Vec<PathBuf> = {
        let mut roots = roots();
        let directories: Vec<PathBuf> = roots.keys().cloned().collect();
        roots.clear();
        directories
    };
    for directory in directories {
        if let Err(error) = remove_patiently(&directory) {
            eprintln!(
                "Cannot remove mutation scratch {}: {error}",
                directory.display()
            );
        }
    }
}

const RECLAIM_WINDOW: Duration = Duration::from_secs(5);
const RECLAIM_PAUSE_MIN: Duration = Duration::from_millis(2);
const RECLAIM_PAUSE_MAX: Duration = Duration::from_millis(50);

pub fn sweep(project: &Path) -> io::Result<()> {
    let temporary = temporary(project)?;
    let Ok(entries) = fs::read_dir(&temporary) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with("mutator-") {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        reclaim(&path, &name);
    }
    Ok(())
}

fn reclaim(directory: &Path, name: &str) {
    let owner = name_pid(name);
    let deadline = Instant::now() + RECLAIM_WINDOW;
    let mut pause = RECLAIM_PAUSE_MIN;
    let mut failure: Option<io::Error> = None;
    loop {
        match owner_state(directory) {
            Owner::Foreign => return,
            Owner::Live if owner.is_none_or(running) => return,
            Owner::Live => {}
            Owner::Gone(file) => {
                let cleared = clear_children(directory);
                drop(file);
                match cleared.and_then(|()| force_remove(directory)) {
                    Ok(()) => return,
                    Err(error) => failure = Some(error),
                }
            }
        }
        if Instant::now() >= deadline {
            match failure {
                Some(error) => eprintln!(
                    "Cannot remove abandoned mutation scratch {}: {error}",
                    directory.display()
                ),
                None => eprintln!(
                    "Cannot remove abandoned mutation scratch {}: its owner lock was still held after {RECLAIM_WINDOW:?}",
                    directory.display()
                ),
            }
            return;
        }
        std::thread::sleep(pause);
        pause = (pause + pause).min(RECLAIM_PAUSE_MAX);
    }
}

enum Owner {
    Gone(fs::File),
    Live,
    Foreign,
}

fn owner_state(directory: &Path) -> Owner {
    let Ok(owner) = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.join("owner"))
    else {
        return Owner::Foreign;
    };
    if lock_file(&owner).is_ok() {
        Owner::Gone(owner)
    } else {
        Owner::Live
    }
}

fn clear_children(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_name() == OsStr::new("owner") {
            continue;
        }
        force_remove(&entry.path())?;
    }
    Ok(())
}

fn name_pid(name: &str) -> Option<u32> {
    name.strip_prefix("mutator-")?
        .split('-')
        .next()?
        .parse()
        .ok()
}

#[cfg(windows)]
fn running(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    let handle = unsafe { OpenProcess(0x0010_0000 | 0x0000_1000, 0, pid) };
    if handle.is_null() {
        return io::Error::last_os_error().raw_os_error() != Some(87);
    }
    let running = unsafe { WaitForSingleObject(handle, 0) } != 0;
    unsafe { CloseHandle(handle) };
    running
}

#[cfg(unix)]
fn running(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn lock_file(owner: &fs::File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: *mut std::ffi::c_void,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LockFileEx(
            file: *mut std::ffi::c_void,
            flags: u32,
            reserved: u32,
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: std::ptr::null_mut(),
    };
    let result = unsafe {
        LockFileEx(
            owner.as_raw_handle(),
            0x0000_0002 | 0x0000_0001,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn lock_file(owner: &fs::File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let rc = unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The temporary directory, refused while it is inside the project.
pub fn temporary(project: &Path) -> io::Result<PathBuf> {
    let given = std::env::temp_dir();
    let resolved = quality_core::paths::resolve(&given);
    let project = quality_core::paths::resolve(project);
    if resolved.starts_with(&project) {
        return Err(io::Error::other(format!(
            "the temporary directory {} is inside the project {}; point TMP at a writable directory outside the project",
            given.display(),
            project.display(),
        )));
    }
    Ok(if given.is_absolute() { given } else { resolved })
}

#[cfg(test)]
pub fn fixture() -> PathBuf {
    temporary(Path::new(env!("CARGO_MANIFEST_DIR")))
        .expect("a writable temporary directory for a fixture")
}

fn nonce() -> u64 {
    use std::{
        collections::hash_map::RandomState,
        hash::{BuildHasher, Hasher},
    };
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default(),
    );
    hasher.finish()
}

fn report_creation(path: &Path, result: io::Result<()>) -> io::Result<()> {
    result.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot create the private directory {}: {error}",
                path.display()
            ),
        )
    })
}

pub fn private_directory(path: &Path) -> io::Result<()> {
    report_creation(path, fs::create_dir(path))
}

pub fn private_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Remove a tree without following links, reporting the first failure.
pub fn force_remove(path: &Path) -> io::Result<()> {
    force_remove_inner(path, None, 0)
}

fn force_remove_inner(
    path: &Path,
    known_type: Option<fs::FileType>,
    depth: usize,
) -> io::Result<()> {
    let file_type = match known_type {
        Some(file_type) => file_type,
        None => match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(metadata) => metadata.file_type(),
            Err(error) => return Err(error),
        },
    };
    if file_type.is_symlink() || !file_type.is_dir() {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileTypeExt;
            if file_type.is_symlink_dir() {
                return match fs::remove_dir(path) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    result => result,
                };
            }
        }
        return match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let mut failure = None;
    let read_dir = match fs::read_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    if depth < 2 {
        let mut children: Vec<(PathBuf, Option<fs::FileType>)> = Vec::new();
        let mut dir_count = 0usize;
        for entry in read_dir {
            match entry {
                Ok(entry) => {
                    let ft = entry.file_type().ok();
                    if ft.is_some_and(|ft| ft.is_dir() && !ft.is_symlink()) {
                        dir_count += 1;
                    }
                    children.push((entry.path(), ft));
                }
                Err(error) => failure = failure.or(Some(error)),
            }
        }
        if dir_count >= 2 {
            let workers = std::thread::available_parallelism()
                .map_or(1, |count| count.get())
                .min(6)
                .min(children.len());
            if workers >= 2 {
                let next = AtomicUsize::new(0);
                let first_error: Mutex<Option<io::Error>> = Mutex::new(None);
                std::thread::scope(|scope| {
                    for _ in 0..workers {
                        let children = &children;
                        let next = &next;
                        let first_error = &first_error;
                        scope.spawn(move || {
                            loop {
                                let index = next.fetch_add(1, Ordering::Relaxed);
                                let Some((child_path, ft)) = children.get(index) else {
                                    break;
                                };
                                if let Err(error) = force_remove_inner(child_path, *ft, depth + 1) {
                                    let mut guard = first_error
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                                    if guard.is_none() {
                                        *guard = Some(error);
                                    }
                                }
                            }
                        });
                    }
                });
                if let Some(error) = first_error
                    .into_inner()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                {
                    failure = failure.or(Some(error));
                }
            } else {
                for (child_path, ft) in children {
                    if let Err(error) = force_remove_inner(&child_path, ft, depth + 1) {
                        failure = failure.or(Some(error));
                    }
                }
            }
        } else {
            for (child_path, ft) in children {
                if let Err(error) = force_remove_inner(&child_path, ft, depth + 1) {
                    failure = failure.or(Some(error));
                }
            }
        }
    } else {
        for entry in read_dir {
            match entry {
                Ok(entry) => {
                    let ft = entry.file_type().ok();
                    if let Err(error) = force_remove_inner(&entry.path(), ft, depth + 1) {
                        failure = failure.or(Some(error));
                    }
                }
                Err(error) => failure = failure.or(Some(error)),
            }
        }
    }
    if let Err(error) = fs::remove_dir(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        failure = failure.or(Some(error));
    }
    failure.map_or(Ok(()), Err)
}

pub fn remove_patiently(path: &Path) -> io::Result<()> {
    retry_while_held(RECLAIM_WINDOW, || force_remove(path))
}

fn retry_while_held<F>(window: Duration, mut remove: F) -> io::Result<()>
where
    F: FnMut() -> io::Result<()>,
{
    let deadline = Instant::now() + window;
    let mut pause = RECLAIM_PAUSE_MIN;
    loop {
        match remove() {
            Ok(()) => return Ok(()),
            Err(error) if !a_handle_held_it(&error) => return Err(error),
            Err(error) => {
                if Instant::now() >= deadline {
                    return Err(error);
                }
                std::thread::sleep(pause);
                pause = (pause + pause).min(RECLAIM_PAUSE_MAX);
            }
        }
    }
}

#[cfg(windows)]
fn a_handle_held_it(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5) | Some(32) | Some(33))
}

#[cfg(unix)]
fn a_handle_held_it(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EBUSY)
}

#[cfg(test)]
mod tests {
    #![cfg_attr(test, allow(clippy::disallowed_methods))]

    use super::{Root, claim, fixture, nonce, private_directory, sweep, temporary};
    use std::{
        env,
        ffi::OsStr,
        fs, io,
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };

    const CHILD: &str = "MUTATOR_SCRATCH_TEST";
    const BASE: &str = "MUTATOR_SCRATCH_TEST_BASE";

    fn test_target() -> PathBuf {
        let executable = env::current_exe().expect("the test executable");
        executable
            .parent()
            .and_then(Path::parent)
            .expect("target/<profile>/deps/<test>")
            .join("tmp")
    }

    fn base(name: &str) -> PathBuf {
        let base = test_target().join(format!("scratch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("create the test base");
        base
    }

    #[cfg(windows)]
    fn directory_link(link: &Path, target: &Path) {
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("start mklink");
        assert!(
            status.success(),
            "mklink /J {} {}",
            link.display(),
            target.display()
        );
    }

    #[cfg(unix)]
    fn directory_link(link: &Path, target: &Path) {
        std::os::unix::fs::symlink(target, link).expect("create directory symlink");
    }

    #[cfg(windows)]
    const HELD_ERRNO: i32 = 32;

    #[cfg(unix)]
    const HELD_ERRNO: i32 = libc::EBUSY;

    #[test]
    fn force_remove_takes_a_directory_link_and_leaves_its_target() {
        let root = base("link");
        let target = test_target().join(format!("scratch-link-target-{}", std::process::id()));
        let _ = fs::remove_dir_all(&target);
        fs::create_dir_all(&target).expect("create the link target");
        fs::write(target.join("kept.txt"), "kept").expect("seed the link target");
        fs::create_dir_all(root.join("inner")).expect("create the directory holding the link");
        directory_link(&root.join("inner").join("link"), &target);

        super::force_remove(&root).expect("remove a tree that holds a directory link");

        assert!(!root.exists(), "the tree that held the link is gone");
        assert!(
            target.join("kept.txt").is_file(),
            "the link's target is untouched"
        );
        let _ = fs::remove_dir_all(&target);
    }

    #[test]
    fn a_held_handle_is_waited_for_until_the_removal_succeeds() {
        let attempts = std::cell::Cell::new(0);
        let result = super::retry_while_held(Duration::from_secs(1), || {
            attempts.set(attempts.get() + 1);
            match attempts.get() {
                1 | 2 => Err(io::Error::from_raw_os_error(HELD_ERRNO)),
                _ => Ok(()),
            }
        });

        result.expect("the third attempt removes it");
        assert_eq!(attempts.get(), 3, "it waited out the two refused attempts");
    }

    #[test]
    fn a_handle_that_never_clears_is_reported_at_the_end_of_the_window() {
        let attempts = std::cell::Cell::new(0);
        let started = Instant::now();
        let result = super::retry_while_held(Duration::from_millis(60), || {
            attempts.set(attempts.get() + 1);
            Err(io::Error::from_raw_os_error(HELD_ERRNO))
        });

        let error = result.expect_err("a handle that never clears is an error");
        assert_eq!(
            error.raw_os_error(),
            Some(HELD_ERRNO),
            "the original error survives"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(60),
            "it spends the whole window before giving up"
        );
        assert!(attempts.get() > 1, "it tries more than once");
    }

    #[test]
    fn an_error_that_is_not_a_held_handle_comes_back_at_once() {
        let attempts = std::cell::Cell::new(0);
        let result = super::retry_while_held(Duration::from_secs(5), || {
            attempts.set(attempts.get() + 1);
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "refused"))
        });

        assert!(result.is_err(), "a refusal is still a refusal");
        assert_eq!(
            attempts.get(),
            1,
            "nothing is waited on that will not clear"
        );
    }

    fn run_isolated(test: &str, tmpdir: &Path, base: &Path) {
        let log_path = base.join("child.log");
        let log = fs::File::create(&log_path).expect("create the child log");
        let status = Command::new(env::current_exe().expect("the test executable"))
            .args(["--exact", &format!("scratch::tests::{test}"), "--nocapture"])
            .env(CHILD, test)
            .env(BASE, base)
            .env("TMP", tmpdir)
            .env("TEMP", tmpdir)
            .env("TMPDIR", tmpdir)
            .stdout(Stdio::from(log.try_clone().expect("clone the child log")))
            .stderr(Stdio::from(log))
            .status()
            .expect("start the isolated test");
        let output = fs::read_to_string(&log_path).unwrap_or_default();
        if !status.success() {
            panic!("isolated check `{test}` failed ({status}):\n{output}");
        }
        let ran = format!("test scratch::tests::{test} ... ok");
        if !output.lines().any(|line| line.trim() == ran) {
            panic!(
                "the isolated child did not run `{test}` (renamed, or the filter does not match); its log:\n{output}"
            );
        }
    }

    fn child_base() -> PathBuf {
        PathBuf::from(env::var_os(BASE).expect("the isolated test base"))
    }

    #[test]
    fn temporary_returns_the_junction_it_was_given() {
        if env::var_os(CHILD).as_deref()
            == Some(OsStr::new("temporary_returns_the_junction_it_was_given"))
        {
            let base = child_base();
            let link = base.join("link");
            let project = base.join("project");
            assert_eq!(
                temporary(&project).expect("temporary directory"),
                link,
                "the granted junction was resolved to its target"
            );
            return;
        }

        let base = base("junction");
        let target = base.join("target");
        let link = base.join("link");
        let project = base.join("project");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&project).unwrap();
        directory_link(&link, &target);

        run_isolated("temporary_returns_the_junction_it_was_given", &link, &base);

        #[cfg(windows)]
        let _ = fs::remove_dir(&link);
        #[cfg(unix)]
        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn root_new_names_the_directory_it_could_not_create() {
        if env::var_os(CHILD).as_deref()
            == Some(OsStr::new(
                "root_new_names_the_directory_it_could_not_create",
            ))
        {
            let base = child_base();
            let project = base.join("project");
            let message = Root::new(&project)
                .err()
                .expect("a scratch directory under a file cannot be created")
                .to_string();
            let blocked = base.join("blocked");
            assert!(
                message.contains(&blocked.display().to_string()),
                "the failure names no path: {message}"
            );
            assert!(
                message.contains("cannot create"),
                "the failure names no operation: {message}"
            );
            return;
        }

        let base = base("uncreatable");
        let project = base.join("project");
        let blocked = base.join("blocked");
        fs::create_dir_all(&project).unwrap();
        fs::write(&blocked, "not a directory").unwrap();

        run_isolated(
            "root_new_names_the_directory_it_could_not_create",
            &blocked.join("child"),
            &base,
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn root_drop_waits_for_a_transient_file_handle() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = base("drop-root");
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let root = Root::new(&project).expect("create a registered root");
        let path = root.path().to_path_buf();
        let held = path.join("held.txt");
        fs::write(&held, "held").unwrap();
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&held)
            .expect("hold a file in the root");
        let start = Instant::now();
        let dropper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            drop(file);
        });
        drop(root);
        let waited = start.elapsed();
        dropper.join().expect("the file holder ended");
        assert!(
            !path.exists(),
            "dropped root survived a released file handle"
        );
        assert!(waited >= Duration::from_millis(300));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_scratch_fixture_does_not_delete_another_live_root() {
        let base = base("scratch-fixture-isolation");
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let root = Root::new(&project).expect("create a registered root");
        let path = root.path().to_path_buf();
        let _ = fs::remove_dir_all(&base);
        assert!(path.exists());
        drop(root);
    }

    const HOLD: &str = "MUTATOR_SCRATCH_HOLD";
    const ROOT_PID: &str = "MUTATOR_SCRATCH_ROOT_PID";

    fn hold_the_root() {
        let base = child_base();
        let pid = env::var(ROOT_PID)
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or_else(std::process::id);
        let root = fixture().join(format!("mutator-{pid}-0-{:016x}", nonce()));
        private_directory(&root).expect("create the held root");
        let owner = claim(&root).expect("claim the held root");
        fs::write(base.join("root"), root.to_str().expect("a utf-8 root"))
            .expect("publish the held root");
        let millis = env::var(HOLD)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1_000);
        std::thread::sleep(Duration::from_millis(millis));
        drop(owner);
    }

    fn spawn_holder(
        test: &str,
        base: &Path,
        root_pid: Option<u32>,
        millis: u64,
    ) -> (Child, PathBuf) {
        let log_path = base.join("holder.log");
        let log = fs::File::create(&log_path).expect("create the holder log");
        let mut command = Command::new(env::current_exe().expect("the test executable"));
        command
            .args(["--exact", &format!("scratch::tests::{test}"), "--nocapture"])
            .env(CHILD, test)
            .env(BASE, base)
            .env(HOLD, millis.to_string())
            .stdout(Stdio::from(log.try_clone().expect("clone the holder log")))
            .stderr(Stdio::from(log));
        if let Some(pid) = root_pid {
            command.env(ROOT_PID, pid.to_string());
        }
        let child = command.spawn().expect("start the lock holder");
        let published = base.join("root");
        let start = Instant::now();
        while !published.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "the lock holder published no root: {}",
                fs::read_to_string(&log_path).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let root = PathBuf::from(fs::read_to_string(&published).expect("the published root"));
        (child, root)
    }

    fn dead_pid() -> u32 {
        let mut child = Command::new(env::current_exe().expect("the test executable"))
            .args(["--exact", "scratch::tests::no_test_has_this_name"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start a child that exits");
        let pid = child.id();
        child.wait().expect("reap the child that exits");
        pid
    }

    #[test]
    fn a_root_whose_owner_is_gone_is_reclaimed_while_its_lock_is_released() {
        const CASE: &str = "a_root_whose_owner_is_gone_is_reclaimed_while_its_lock_is_released";
        if env::var_os(CHILD).as_deref() == Some(OsStr::new(CASE)) {
            hold_the_root();
            return;
        }
        let base = base("dying-owner");
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let (mut holder, root) = spawn_holder(CASE, &base, Some(dead_pid()), 500);
        let start = Instant::now();
        sweep(&project).expect("sweep");
        let waited = start.elapsed();
        let status = holder.wait().expect("the lock holder ended");
        assert!(status.success(), "the lock holder {status}");
        assert!(
            !root.exists(),
            "the sweep left a root whose owner is gone: {}",
            root.display()
        );
        assert!(
            waited >= Duration::from_millis(300),
            "the sweep removed a root whose owner lock was still held: {waited:?}"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_root_whose_owner_is_running_is_left_alone_at_once() {
        const CASE: &str = "a_root_whose_owner_is_running_is_left_alone_at_once";
        if env::var_os(CHILD).as_deref() == Some(OsStr::new(CASE)) {
            hold_the_root();
            return;
        }
        let base = base("live-owner");
        let project = base.join("project");
        fs::create_dir_all(&project).unwrap();
        let (mut holder, root) = spawn_holder(CASE, &base, None, 30_000);
        let start = Instant::now();
        sweep(&project).expect("sweep");
        let waited = start.elapsed();
        let kept = root.exists();
        let _ = holder.kill();
        let _ = holder.wait();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&base);
        assert!(
            kept,
            "the sweep removed the root of a run that is still working: {}",
            root.display()
        );
        assert!(
            waited < Duration::from_millis(2_500),
            "the sweep waited {waited:?} on a live owner instead of moving on"
        );
    }
}
