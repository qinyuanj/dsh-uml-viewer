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
