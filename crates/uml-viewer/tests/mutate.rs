use crate::binary;
use std::fs;

#[test]
fn mutate_binary_exposes_help_and_usage_errors() {
    let help = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/mutate/help.txt"
    ))
    .unwrap();
    let output = binary(["mutate", "--nope", "--help"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, help);
    assert!(output.stderr.is_empty());

    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("--copy <path>"));
    let entry = text
        .split("  --copy <path>")
        .nth(1)
        .and_then(|rest| rest.split("\n  --").next())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(entry.contains("parent directory itself"));
    assert!(entry.contains("reserved"));
    for reserved in mutator::slot::Entry::ALL {
        assert!(
            entry.contains(reserved.name()),
            "{}: {entry:?}",
            reserved.name()
        );
    }

    for (arguments, message) in [
        (vec!["--nope"], "Unknown option: --nope"),
        (
            vec!["--timeout-factor", "fast"],
            "could not convert string to float: 'fast'",
        ),
        (
            vec!["--mutation-warning", "many"],
            "invalid literal for int() with base 10: 'many'",
        ),
        (
            vec!["--lines", "x"],
            "invalid literal for int() with base 10: 'x'",
        ),
        (
            vec!["--scan", "--max-workers", "2"],
            "--scan cannot be combined with --max-workers",
        ),
    ] {
        let output = binary(std::iter::once("mutate").chain(arguments.iter().copied()));
        assert_eq!(output.status.code(), Some(1), "{arguments:?}");
        let mut expected = format!("{message}\n\n").into_bytes();
        expected.extend_from_slice(&help);
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&expected),
            "{arguments:?}"
        );
    }
}
