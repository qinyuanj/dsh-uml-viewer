use std::sync::atomic::{AtomicI32, Ordering};

static STOP: AtomicI32 = AtomicI32::new(0);

pub fn pending() -> Option<i32> {
    match STOP.load(Ordering::Relaxed) {
        0 => None,
        signum => Some(signum),
    }
}

pub fn name(signum: i32) -> &'static str {
    match signum {
        2 => "SIGINT",
        15 => "SIGTERM",
        21 => "SIGBREAK",
        _ => "a stop signal",
    }
}

#[cfg(windows)]
mod platform {
    use super::STOP;
    use std::sync::atomic::Ordering;

    const CTRL_C_EVENT: u32 = 0;
    const CTRL_BREAK_EVENT: u32 = 1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    unsafe extern "system" fn stop(event: u32) -> i32 {
        let signum = match event {
            CTRL_C_EVENT => 2,
            CTRL_BREAK_EVENT => 21,
            _ => return 0,
        };
        STOP.store(signum, Ordering::Relaxed);
        1
    }

    pub struct Armed;

    impl Armed {
        pub fn new() -> Self {
            STOP.store(0, Ordering::Relaxed);
            unsafe {
                SetConsoleCtrlHandler(Some(stop), 1);
            }
            Self
        }
    }

    impl Drop for Armed {
        fn drop(&mut self) {
            unsafe {
                SetConsoleCtrlHandler(Some(stop), 0);
            }
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::STOP;
    use std::sync::atomic::Ordering;

    extern "C" fn stop(signum: libc::c_int) {
        STOP.store(signum, Ordering::Relaxed);
    }

    pub struct Armed {
        prev_int: libc::sigaction,
        prev_term: libc::sigaction,
    }

    impl Armed {
        pub fn new() -> Self {
            STOP.store(0, Ordering::Relaxed);
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = stop as *const () as usize;
            unsafe { libc::sigemptyset(&mut action.sa_mask) };
            action.sa_flags = 0;
            let mut prev_int: libc::sigaction = unsafe { std::mem::zeroed() };
            let mut prev_term: libc::sigaction = unsafe { std::mem::zeroed() };
            unsafe {
                libc::sigaction(libc::SIGINT, &action, &mut prev_int);
                libc::sigaction(libc::SIGTERM, &action, &mut prev_term);
            }
            Self {
                prev_int,
                prev_term,
            }
        }
    }

    impl Drop for Armed {
        fn drop(&mut self) {
            unsafe {
                libc::sigaction(libc::SIGINT, &self.prev_int, std::ptr::null_mut());
                libc::sigaction(libc::SIGTERM, &self.prev_term, std::ptr::null_mut());
            }
        }
    }
}

pub use platform::Armed;
