use crate::cli;
use crate::metrics::{ChangedInput, ChangedInputs, TestInputScope};

fn parse(args: &[&str]) -> Result<cli::Options, String> {
    cli::parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
}

#[test]
fn copy_lines_and_changed_input_options() {
    let options = parse(&[
        "--copy",
        "../contracts",
        "-s",
        "src",
        "--copy",
        "../shared",
        "app.py",
    ])
    .unwrap();
    assert_eq!(options.copies, ["../contracts", "../shared"]);
    assert!(
        parse(&["--no-coverage", "app.py"])
            .unwrap()
            .copies
            .is_empty()
    );
    for bad in [
        &["--copy"][..],
        &["--copy", ""][..],
        &["--copy", "--root", "."][..],
    ] {
        assert_eq!(parse(bad).err().as_deref(), Some("--copy requires a value"));
    }

    let legacy = parse(&["--lines", "10"]).unwrap().lines.unwrap();
    assert!(legacy.contains("crates/ir/src/lib.rs", 10));
    assert!(!legacy.contains("crates/ir/src/lib.rs", 11));
    let qualified = parse(&[
        "--lines",
        "crates/ir/src/lib.rs:10,crates\\scene\\src\\dry.rs:4",
    ])
    .unwrap()
    .lines
    .unwrap();
    assert!(qualified.contains("crates/ir/src/lib.rs", 10));
    assert!(qualified.contains("crates/scene/src/dry.rs", 4));
    assert!(!qualified.contains("crates/ir/src/lib.rs", 4));
    for bad in [
        "0",
        "crates/ir/src/lib.rs:0",
        ":4",
        "10,crates/scene/src/dry.rs:4",
    ] {
        assert!(parse(&["--lines", bad]).is_err(), "{bad}");
    }

    assert_eq!(
        parse(&["--copy", "../contracts"])
            .unwrap()
            .test_input_scope(),
        TestInputScope::Global
    );
    let confirmed = parse(&[
        "--changed-input",
        "src/a.rs",
        "--deleted-input",
        "old.rs",
        "--copy",
        "../contracts",
        "--confirm-changed-inputs",
    ])
    .unwrap();
    let canonical = confirmed.test_input_scope().canonical();
    assert!(
        canonical.contains("src/a.rs")
            && canonical.contains("old.rs")
            && canonical.contains("../contracts")
    );
    assert_eq!(
        parse(&["--changed-input", "src/a.rs"])
            .unwrap()
            .test_input_scope(),
        TestInputScope::Changed(ChangedInputs {
            inputs: [ChangedInput::changed("src/a.rs")].into_iter().collect(),
            confirmed: false,
        })
    );
}
