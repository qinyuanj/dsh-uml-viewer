use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::crap::Project;

const ALPHA: &str = "def alpha(xs):\n    ys = filter(xs, odd)\n    return map(ys, inc)\n";
const BETA: &str = "def beta(items):\n    kept = filter(items, even)\n    return map(kept, dec)\n";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_fixture(name: &str, target: &Path, newline: &str) {
    fn walk(source: &Path, target: &Path, newline: &str) {
        fs::create_dir_all(target).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let path = entry.unwrap().path();
            let dest = target.join(path.file_name().unwrap());
            if path.is_dir() {
                walk(&path, &dest, newline);
            } else {
                let text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                fs::write(dest, text.replace('\n', newline)).unwrap();
            }
        }
    }
    walk(&repo().join("fixtures/dry").join(name), target, newline);
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .args(["dry", "--root"])
        .arg(root)
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

fn text(output: &[u8]) -> String {
    String::from_utf8(output.to_vec()).unwrap()
}

fn git(root: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn outside_project_selection_and_malformed_lua_preserve_snapshot() {
    let base = Project::new();
    let project = base.root.join("project");
    fs::create_dir_all(&project).unwrap();
    let external = base.root.join("external");
    fs::create_dir_all(&external).unwrap();
    let source = external.join("outside.py");
    fs::write(&source, "def value():\n    return 1\n").unwrap();
    let snapshot = project.join(".metrics/dry.edn");
    fs::create_dir_all(snapshot.parent().unwrap()).unwrap();
    fs::write(&snapshot, b"previous snapshot\n").unwrap();
    for args in [
        vec!["-s", external.to_str().unwrap()],
        vec![external.to_str().unwrap()],
        vec![source.to_str().unwrap()],
    ] {
        let output = run(&project, &args);
        assert_eq!(output.status.code(), Some(1));
        assert!(text(&output.stderr).contains("outside the project root"));
        assert_eq!(fs::read(&snapshot).unwrap(), b"previous snapshot\n");
    }

    let bad = Project::new();
    bad.write("src/a.lua", "function f(q return q end\n");
    bad.write(".metrics/dry.edn", "old\n");
    let output = run(&bad.root, &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("Lua source does not parse: src/a.lua"));
    assert_eq!(
        fs::read(bad.root.join(".metrics/dry.edn")).unwrap(),
        b"old\n"
    );
}

#[test]
fn lua_and_crlf_sources_match_lf_golden_bytes() {
    let golden = fs::read(repo().join("fixtures/dry/lua_project-original.edn")).unwrap();
    for newline in ["\n", "\r\n"] {
        let project = Project::new();
        copy_fixture("lua_project", &project.root, newline);
        let output = run(&project.root, &["--edn"]);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(output.stdout, golden);
        assert_eq!(
            fs::read(project.root.join(".metrics/dry.edn")).unwrap(),
            golden
        );
    }
}

#[test]
fn changed_selects_new_files_in_subdirectory_and_reports_non_git_root() {
    let project = Project::new();
    git(&project.root, &["init", "-q"]);
    git(
        &project.root,
        &["config", "user.email", "dryer@example.com"],
    );
    git(&project.root, &["config", "user.name", "dryer"]);
    project.write("sub/old.py", "x = 1\n");
    git(&project.root, &["add", "."]);
    git(&project.root, &["commit", "-qm", "base"]);
    project.write("sub/fresh/a b.py", ALPHA);
    project.write("sub/fresh/c.py", BETA);
    project.write("sub/fresh/test_c.py", BETA);
    project.write("other/d.py", ALPHA);
    let output = run(
        &project.root.join("sub"),
        &["--changed", "--min-lines", "3", "--min-nodes", "1"],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output.stdout),
        "DUPLICATE score=1.00\n  fresh/a b.py:1-3\n  fresh/c.py:1-3\n"
    );

    let non_git = Project::new();
    let output = Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .args(["dry", "--root"])
        .arg(&non_git.root)
        .arg("--changed")
        .current_dir(&non_git.root)
        .env("LC_ALL", "C")
        .env("GIT_CEILING_DIRECTORIES", non_git.root.parent().unwrap())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stderr).contains("not a git repository"));
    assert_eq!(output.stdout, b"No source files to analyze.\n");
}
