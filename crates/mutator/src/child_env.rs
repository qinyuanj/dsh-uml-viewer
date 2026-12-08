use std::ffi::{OsStr, OsString};

const OUTER_SETTINGS: &[&str] = &[
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "LLVM_PROFILE_FILE",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_TARGET_DIR",
];

pub(crate) fn inherited_removals() -> Vec<OsString> {
    std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| is_outer_setting(name))
        .collect()
}

fn is_outer_setting(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_uppercase();
    OUTER_SETTINGS.contains(&name.as_str()) || name.starts_with("CARGO_LLVM_COV")
}
