use std::io::Write;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};

pub fn stdout_to_stderr<T>(work: impl FnOnce() -> T) -> T {
    let _ = std::io::stdout().flush();
    // SAFETY: reading and setting this process's standard handles.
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
