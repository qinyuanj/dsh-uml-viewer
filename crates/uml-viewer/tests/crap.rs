use std::process::Command;

pub use crate::support::{Project, canonical, crap_in, stderr, stdout};

fn help() -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .args(["crap", "--help"])
        .output()
        .unwrap();
    assert_eq!(Some(0), output.status.code());
    stdout(&output)
}

fn manifest(project: &Project, name: &str) {
    project.write(
        "Cargo.toml",
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
    );
}

#[test]
fn usage_errors_and_help_contract() {
    let help = help();
    assert!(help.starts_with("Usage: crapper [options] [path-or-filter ...]\n"));
    assert!(help.contains("--exclude"));
    assert!(help.contains("outside the source roots"));
    assert!(help.contains("3 when --threshold was given with coverage"));
    let p = Project::new();
    for (args, message) in [
        (&["--nope"][..], "Unknown option: --nope"),
        (&["-s"][..], "-s requires a value"),
        (
            &["--coverage-command", "--changed"][..],
            "--coverage-command requires a value",
        ),
        (
            &["--threshold", "high"][..],
            "--threshold requires a number",
        ),
        (
            &["--threshold", "1__0.5"][..],
            "--threshold requires a number",
        ),
        (&["--threshold", ""][..], "--threshold requires a value"),
        (
            &["--no-coverage", "--coverage-command", "true"][..],
            "--no-coverage cannot be combined with --coverage-command",
        ),
        (&["--exclude"][..], "--exclude requires a value"),
        (
            &["--lua-shards", "0"][..],
            "--lua-shards requires a positive integer",
        ),
    ] {
        let result = p.crap(args);
        assert_eq!(Some(1), result.status.code(), "{args:?}");
        assert_eq!("", stdout(&result));
        assert_eq!(format!("{message}\n\n{help}"), stderr(&result), "{args:?}");
    }
    let result = p.crap(&["-h", "--nope"]);
    assert_eq!(Some(0), result.status.code());
    assert_eq!(help, stdout(&result));
}

#[test]
fn scope_exclusions_and_windows_paths() {
    let p = Project::new();
    manifest(&p, "demo");
    for (path, name) in [
        ("src/lib.rs", "root"),
        ("src/gen/skip.rs", "generated"),
        ("src/space dir/a.rs", "spaced"),
        ("other/out.rs", "outside"),
        ("tests/it.rs", "it"),
    ] {
        p.write(path, &format!("pub fn {name}() {{}}\n"));
    }

    let result = p.crap(&["--no-coverage", "-s", "src", "--exclude", r"src\gen"]);
    assert_eq!(Some(0), result.status.code(), "{}", stderr(&result));
    assert_eq!(p.names(), ["root", "spaced"]);
    let expected_wrote = format!(
        "Wrote {}\n",
        p.root.join(".metrics").join("crap.edn").display()
    );
    assert!(
        stderr(&result).ends_with(&expected_wrote),
        "{}",
        stderr(&result)
    );

    let skipped = p.crap(&["--no-coverage", "-s", "src", "other/out.rs"]);
    assert_eq!(Some(0), skipped.status.code());
    assert!(stderr(&skipped).contains("outside the source roots"));
}

#[test]
fn threshold_statuses_and_snapshot_preservation() {
    let p = Project::new();
    manifest(&p, "demo");
    p.write(
        "src/lib.rs",
        "pub fn choose(x: bool) -> i32 {\n    if x { 1 } else { 0 }\n}\n",
    );
    p.write(
        "target/coverage/rust/lcov.info",
        "SF:src/lib.rs\nDA:1,1\nDA:2,1\nDA:3,1\nLF:3\nLH:3\nend_of_record\n",
    );
    let pass = p.crap(&["--use-existing-coverage", "--threshold", "30"]);
    assert_eq!(Some(0), pass.status.code(), "{}", stderr(&pass));

    p.write(
        "target/coverage/rust/lcov.info",
        "SF:src/lib.rs\nDA:1,0\nDA:2,0\nDA:3,0\nLF:3\nLH:0\nend_of_record\n",
    );
    let exceeded = p.crap(&["--use-existing-coverage", "--threshold", "1"]);
    assert_eq!(Some(2), exceeded.status.code(), "{}", stderr(&exceeded));
    assert!(stderr(&exceeded).contains("CRAP threshold exceeded"));

    p.write("target/coverage/rust/lcov.info", "");
    let unmeasured = p.crap(&["--use-existing-coverage", "--threshold", "30"]);
    assert_eq!(Some(3), unmeasured.status.code(), "{}", stderr(&unmeasured));

    let previous = p.snapshot().unwrap();
    let failed = p.crap(&["--coverage-command", "exit /b 1"]);
    assert_eq!(Some(1), failed.status.code());
    assert_eq!(p.snapshot().unwrap(), previous);
}

#[test]
fn rust_functions_methods_and_cfg_test_filtering() {
    let p = Project::new();
    manifest(&p, "demo");
    p.write(
        "src/lib.rs",
        r#"
pub fn choose(x: i32) -> i32 {
    if x > 0 { x } else { -x }
}
pub struct App;
impl App {
    pub fn run(&self) -> i32 { 1 }
}
#[cfg(test)]
mod tests {
    pub fn helper() { if true {} }
}
#[cfg(not(test))]
pub fn shipped() {}
#[cfg(feature = "test")]
pub fn feature_named_test() {}
"#,
    );
    let result = p.crap(&["--no-coverage"]);
    assert_eq!(Some(0), result.status.code(), "{}", stderr(&result));
    let mut entries = p.entries();
    entries.sort();
    assert_eq!(
        entries,
        vec![
            ("demo".into(), "choose".into(), 2),
            ("demo".into(), "feature_named_test".into(), 1),
            ("demo".into(), "shipped".into(), 1),
            ("demo::App".into(), "run".into(), 1),
        ]
    );
}
