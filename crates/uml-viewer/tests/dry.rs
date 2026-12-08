use std::fs;
use std::process::{Command, Output};

use crate::crap::Project;

fn run(project: &Project, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
        .arg("dry")
        .arg("--root")
        .arg(&project.root)
        .args(args)
        .current_dir(&project.root)
        .output()
        .unwrap()
}

#[test]
fn help_and_empty_scans_match_contract() {
    let project = Project::new();
    let output = run(&project, &["--help"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        output.stdout,
        include_bytes!("../../../fixtures/dry/help.txt")
    );
    assert!(output.stderr.is_empty());

    project.write("src/other.py", "def duplicate():\n    return 1\n");
    project.write("src/other.lua", "function M.one()\n  return 1\nend\n");
    let output = run(&project, &["--edn"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"{:candidates []}\n");
    assert_eq!(
        fs::read(project.root.join(".metrics/dry.edn")).unwrap(),
        output.stdout
    );
    let expected_stderr = format!(
        "Wrote {}\n",
        project.root.join(".metrics").join("dry.edn").display()
    );
    assert_eq!(String::from_utf8(output.stderr).unwrap(), expected_stderr);
}

#[test]
fn argument_and_exit_contract() {
    let project = Project::new();
    for (args, code, message) in [
        (&["--nope"][..], 1, "Unknown option: --nope\n\nUsage: dryer"),
        (&["--root"][..], 1, "--root requires a value"),
        (&["--min-lines", ""][..], 1, "--min-lines requires a value"),
        (
            &["--threshold", "nope"][..],
            1,
            "--threshold requires a number",
        ),
        (
            &["--min-nodes", "1.5"][..],
            1,
            "--min-nodes requires an integer",
        ),
        (&["--format", "csv"][..], 2, "Unknown format: csv\n"),
        (&["--exclude"][..], 1, "--exclude requires a value"),
        (
            &["--min-lines", "--min-nodes", "1"][..],
            1,
            "--min-lines requires a value",
        ),
        (
            &["--exclude", "../outside"][..],
            1,
            "--exclude must be a path or glob inside the project root",
        ),
    ] {
        let output = run(&project, args);
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .starts_with(message),
            "{args:?}"
        );
        assert!(output.stdout.is_empty());
    }

    let accepted = run(&project, &["--min-lines", &"1".repeat(4300)]);
    assert_eq!(accepted.status.code(), Some(0));
    let refused = run(&project, &["--min-nodes", &"1".repeat(4301)]);
    assert_eq!(refused.status.code(), Some(1));

    project.write("src/one.rs", "pub fn one() {}\n");
    let output = run(
        &project,
        &["--edn", "--text", "--min-lines", "1", "--min-nodes", "0"],
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"No duplicate candidates found.\n");
}
