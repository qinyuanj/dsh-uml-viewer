use std::fs;
use std::path::{Path, PathBuf};

use super::crap::{Project, crap_in};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if matches!(name.to_str(), Some("target" | "Cargo.lock" | ".cpcache")) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy_tree(&path, &to.join(&name));
        } else {
            fs::copy(&path, to.join(&name)).unwrap();
        }
    }
}

#[cfg(windows)]
const COPY_FRESH_LCOV: &str =
    r"mkdir coverage 2>NUL & copy /Y fixture.lcov coverage\lcov.info >NUL";
#[cfg(not(windows))]
const COPY_FRESH_LCOV: &str = r"mkdir -p coverage && cp -f fixture.lcov coverage/lcov.info";

fn prepare(scenario: &Path, project: &Project) -> Vec<String> {
    let crap = repo().join("fixtures/crap");
    let mut args = Vec::new();
    for line in fs::read_to_string(scenario).unwrap().lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let (word, rest) = line.split_once(' ').unwrap();
        match word {
            "project" => {
                let source = match rest {
                    "rust" | "go" | "java" | "clojure" | "language-edges" => crap.join(rest),
                    "rust-fixture" | "python-fixture" | "typescript-fixture" | "lua-fixture" => {
                        repo().join(rest)
                    }
                    other => panic!("unknown project {other}"),
                };
                copy_tree(&source, &project.root);
            }
            "file" => {
                let (source, destination) = rest.split_once(' ').unwrap();
                let target = project.root.join(destination);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                fs::copy(crap.join(source), target).unwrap();
            }
            "crlf" => {
                let path = project.root.join(rest);
                let text = fs::read_to_string(&path).unwrap();
                fs::write(&path, text.replace('\n', "\r\n")).unwrap();
            }
            "arg" => args.push(rest.replace("{COPY_FRESH_LCOV}", COPY_FRESH_LCOV)),
            other => panic!("{}: unknown line {other}", scenario.display()),
        }
    }
    args
}

fn normalize(stderr: &str, root: &Path) -> String {
    let mut text = stderr.replace("\r\n", "\n");
    for form in [
        root.display().to_string(),
        root.display().to_string().replace('\\', "/"),
    ] {
        text = text.replace(&form, "<ROOT>");
    }
    text.split('\n')
        .filter(|line| !line.starts_with("+ ("))
        .map(|line| {
            line.split(' ')
                .map(|word| {
                    if word.contains("<ROOT>") {
                        word.replace(std::path::MAIN_SEPARATOR, "<SEP>")
                    } else {
                        word.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn representative_crap_scenarios_match_goldens() {
    let goldens = repo().join("fixtures/crap/goldens");
    let mut scenarios: Vec<PathBuf> = fs::read_dir(&goldens)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("scenario").is_file())
        .collect();
    scenarios.sort();
    assert_eq!(scenarios.len(), 14);

    let mut failures = Vec::new();
    for dir in &scenarios {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let project = Project::new();
        let args = prepare(&dir.join("scenario"), &project);
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = crap_in(&project.root, &project.root, &argv);
        let exit: i32 = fs::read_to_string(dir.join("exit"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        if output.status.code() != Some(exit) {
            failures.push(format!(
                "{name}: exit {:?}, expected {exit}",
                output.status.code()
            ));
        }
        let published = fs::read(project.root.join(".metrics/crap.edn")).ok();
        let golden = fs::read(dir.join("crap.edn")).ok();
        if published != golden {
            failures.push(format!("{name}: crap.edn differs"));
        }
        if output.stdout != fs::read(dir.join("stdout")).unwrap() {
            failures.push(format!("{name}: stdout differs"));
        }
        let stderr = normalize(&String::from_utf8_lossy(&output.stderr), &project.root);
        let golden_stderr = fs::read_to_string(dir.join("stderr")).unwrap();
        if stderr != golden_stderr {
            failures.push(format!(
                "{name}: stderr differs\n--- actual\n{stderr}\n--- golden\n{golden_stderr}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
