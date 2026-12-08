use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

struct Project {
    base: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new() -> Project {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "uml-viewer-quality-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("project");
        fs::create_dir_all(&root).unwrap();
        Project {
            base,
            root: super::crap::canonical(&root),
        }
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn config(&self, text: &str) {
        self.write("uml-quality.json", text);
    }

    fn quality(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
            .arg("quality")
            .arg(args[0])
            .arg("--root")
            .arg(&self.root)
            .args(&args[1..])
            .current_dir(&self.root)
            .output()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn checked(output: &Output, operation: &str, root: &Path) -> serde_json::Value {
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1, "expected one JSON line on stdout:\n{text}");
    let record: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(record["version"], 1);
    assert_eq!(record["operation"], operation);
    assert_eq!(record["projectRoot"], root.to_string_lossy().as_ref());
    assert_eq!(record["exitCode"], output.status.code().unwrap());
    let mut keys: Vec<&str> = record
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "configured",
            "crapScope",
            "exitCode",
            "operation",
            "projectRoot",
            "reason",
            "tool",
            "validResult",
            "version"
        ]
    );
    record
}

struct Fake {
    argv: Vec<String>,
    log: PathBuf,
}

impl Fake {
    fn new(project: &Project, code: i32) -> Option<Fake> {
        let log = project.base.join("argv.log");
        let probe = Command::new("python")
            .args(["-c", "import sys; print(sys.executable)"])
            .output();
        let python = probe
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())?;
        let script = project.base.join("fake.py");
        fs::write(
            &script,
            format!(
                "import sys\nopen(r'{}', 'wb').write(b''.join(a.encode('utf-8') + b'\\0' for a in sys.argv[1:]))\nprint('fake-stdout')\nsys.exit({code})\n",
                log.display()
            ),
        )
        .unwrap();
        Some(Fake {
            argv: vec![python, script.to_string_lossy().into_owned()],
            log,
        })
    }

    fn received(&self) -> Option<Vec<String>> {
        let bytes = fs::read(&self.log).ok()?;
        Some(
            String::from_utf8(bytes)
                .unwrap()
                .split_terminator('\0')
                .map(str::to_string)
                .collect(),
        )
    }

    fn json_argv(&self, extra: &[&str]) -> String {
        let mut argv = self.argv.clone();
        argv.extend(extra.iter().map(|s| s.to_string()));
        serde_json::to_string(&argv).unwrap()
    }
}

fn operations(crap: &str, mutate: &str, dry: Option<&str>) -> String {
    let dry = dry.map(|d| format!(",\"dry\":{d}")).unwrap_or_default();
    format!(r#"{{"version":1,"operations":{{"crap":{crap},"mutate":{mutate}{dry}}}}}"#)
}

#[test]
fn usage_config_scope_and_wrapper_errors() {
    for args in [&[][..], &["lint"][..]] {
        let output = crate::binary(std::iter::once("quality").chain(args.iter().copied()));
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }

    let project = Project::new();
    project.write("src/lib.rs", "pub fn a() {}\n");

    project.config("{bad");
    let output = project.quality(&["crap"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        checked(&output, "crap", &project.root)["validResult"],
        false
    );

    let wrapper = r#"{"argv":["tool.cmd"],"forwardArgs":"none","scope":"whole-tree","validResultExitCodes":[0]}"#;
    project.config(&operations(wrapper, wrapper, None));
    let output = project.quality(&["crap"]);
    assert_eq!(output.status.code(), Some(1));
    let record = checked(&output, "crap", &project.root);
    assert_eq!(record["validResult"], false);
    assert!(
        record["reason"]
            .as_str()
            .unwrap()
            .contains(".ps1/.bat/.cmd")
    );

    project.config(r#"{"version":1,"standardTools":{"sourceRoots":["src"]}}"#);
    let output = project.quality(&["crap", "--source-root", "other"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        checked(&output, "crap", &project.root)["validResult"],
        false
    );

    let output = project.quality(&["mutate"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        checked(&output, "mutate", &project.root)["validResult"],
        false
    );
}

#[test]
fn operation_overrides_forward_args_and_check_exit_codes() {
    let project = Project::new();
    let Some(fake) = Fake::new(&project, 3) else {
        return;
    };
    let crap = format!(
        r#"{{"argv":{},"forwardArgs":"none","scope":"whole-tree","validResultExitCodes":[0]}}"#,
        fake.json_argv(&["--fixed"])
    );
    let mutate = format!(
        r#"{{"argv":{},"forwardArgs":"append","validResultExitCodes":[0,3]}}"#,
        fake.json_argv(&["--base"])
    );
    project.config(&operations(&crap, &mutate, None));

    let output = project.quality(&["mutate", "a.rs", "b.rs"]);
    assert_eq!(output.status.code(), Some(3));
    let record = checked(&output, "mutate", &project.root);
    assert_eq!(record["validResult"], true);
    assert_eq!(record["configured"], true);
    assert!(stderr(&output).contains("fake-stdout"));
    assert_eq!(fake.received().unwrap(), vec!["--base", "a.rs", "b.rs"]);

    let output = project.quality(&["crap", "ignored.rs"]);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        checked(&output, "crap", &project.root)["validResult"],
        false
    );
    assert_eq!(fake.received().unwrap(), vec!["--fixed"]);
}

#[test]
fn standard_crap_dry_and_mutate_scan_work_through_quality() {
    let project = Project::new();
    project.config(
        r#"{"version":1,"standardTools":{"sourceRoots":["src"],"crapperOptions":["--no-coverage"]}}"#,
    );
    project.write("src/lib.rs", "pub fn a(x: i64) -> i64 { x + 1 }\n");
    project.write(
        "src/main.go",
        "package main\n\nfunc value() bool { return true }\n",
    );

    let output = project.quality(&["crap"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let record = checked(&output, "crap", &project.root);
    assert_eq!(record["validResult"], true);
    assert_eq!(record["crapScope"], "whole-tree");
    assert!(project.root.join(".metrics/crap.edn").is_file());

    let output = project.quality(&["dry"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(checked(&output, "dry", &project.root)["validResult"], true);
    assert!(project.root.join(".metrics/dry.edn").is_file());

    let output = project.quality(&["mutate", "--scan", "src/main.go"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        checked(&output, "mutate", &project.root)["validResult"],
        true
    );
    assert!(stderr(&output).contains("Scan: 1 mutation sites in src/main.go"));
}

#[test]
fn crapper_threshold_exit_2_is_valid_but_exit_3_is_invalid() {
    let project = Project::new();
    project.write(
        "src/lib.rs",
        "\npub fn choose(x: bool) -> i32 {\n    if x { 1 } else { 0 }\n}\n",
    );
    let configure = |coverage: &str| {
        project.write("src/lcov.txt", coverage);
        project.write("coverage/.keep", "");
        #[cfg(windows)]
        let config = r#"{"version":1,"standardTools":{"sourceRoots":["src"],"crapperOptions":["--coverage-command","type src\\lcov.txt > coverage\\lcov.info","--threshold","1"]}}"#;
        #[cfg(not(windows))]
        let config = r#"{"version":1,"standardTools":{"sourceRoots":["src"],"crapperOptions":["--coverage-command","cat src/lcov.txt > coverage/lcov.info","--threshold","1"]}}"#;
        project.config(config);
    };
    configure("SF:src/lib.rs\nDA:2,0\nDA:3,0\nLF:2\nLH:0\nend_of_record\n");
    let output = project.quality(&["crap"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(checked(&output, "crap", &project.root)["validResult"], true);

    project.write("src/other.rs", "// no functions\n");
    configure("SF:src/other.rs\nDA:1,1\nLF:1\nLH:1\nend_of_record\n");
    let output = project.quality(&["crap"]);
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert_eq!(
        checked(&output, "crap", &project.root)["validResult"],
        false
    );
}

#[test]
fn default_manifest_and_operations_without_dry_use_standard_tools() {
    let project = Project::new();
    project.write("src/lib.rs", "pub fn one() -> i64 { 1 }\n");
    let output = project.quality(&["dry"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(checked(&output, "dry", &project.root)["tool"], "dryer");

    let op = r#"{"argv":["unused"],"forwardArgs":"none","scope":"whole-tree","validResultExitCodes":[0]}"#;
    project.config(&operations(op, op, None));
    let output = project.quality(&["dry"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let record = checked(&output, "dry", &project.root);
    assert_eq!(record["configured"], false);
    assert_eq!(record["tool"], "dryer");
}
