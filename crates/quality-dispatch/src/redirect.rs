use std::io::Write;

#[cfg(windows)]
pub fn stdout_to_stderr<T>(work: impl FnOnce() -> T) -> T {
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };
    let _ = std::io::stdout().flush();
    let saved = unsafe {
        let saved = GetStdHandle(STD_OUTPUT_HANDLE);
        let error = GetStdHandle(STD_ERROR_HANDLE);
        (SetStdHandle(STD_OUTPUT_HANDLE, error) != 0).then_some(saved)
    };
    let result = work();
    let _ = std::io::stdout().flush();
    if let Some(saved) = saved {
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, saved);
        }
    }
    result
}

#[cfg(unix)]
pub fn stdout_to_stderr<T>(work: impl FnOnce() -> T) -> T {
    struct Restore(i32);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::io::stdout().flush();
            unsafe {
                libc::dup2(self.0, libc::STDOUT_FILENO);
                libc::close(self.0);
            }
        }
    }
    let _ = std::io::stdout().flush();
    let saved = unsafe { libc::dup(libc::STDOUT_FILENO) };
    let _guard = if saved >= 0 {
        if unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } >= 0 {
            Some(Restore(saved))
        } else {
            unsafe { libc::close(saved) };
            None
        }
    } else {
        None
    };
    work()
}
