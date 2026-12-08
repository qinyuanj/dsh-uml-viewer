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

pub enum Ended {
    Exited(i32),
    Timeout,
    Stopped,
}

#[cfg(windows)]
#[path = "process_windows.rs"]
mod imp;

#[cfg(unix)]
#[path = "process_unix.rs"]
mod imp;

pub use imp::{
    PipedSupervised, Supervised, output, run, start_piped_supervised_with_env_removals,
    start_supervised, start_supervised_with_env_removals, supervise, which,
};

pub(crate) use imp::npm_argv;
