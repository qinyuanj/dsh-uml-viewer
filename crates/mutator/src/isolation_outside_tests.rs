use super::{Outside, resolve_outside};
use crate::scratch::Root;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn temporary() -> (Root, PathBuf, PathBuf) {
    let temporary = Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let parent = temporary.path().join("workspace");
    let project = parent.join("app");
    fs::create_dir_all(&project).unwrap();
    (temporary, project, parent)
}

fn req(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_string()).collect()
}

#[test]
fn outside_paths_resolve_deduplicate_and_reject_invalid_or_reserved_targets() {
    let (_temporary, project, parent) = temporary();
    fs::create_dir_all(parent.join("shared/contracts")).unwrap();
    fs::write(parent.join("tool.toml"), "x = 1\n").unwrap();
    let got = resolve_outside(
        &project,
        &req(&["../shared/contracts", "../tool.toml", "../tool.toml"]),
    )
    .unwrap();
    assert_eq!(
        got,
        vec![
            Outside {
                source: quality_core::paths::resolve(&parent.join("shared/contracts")),
                relative: PathBuf::from("shared").join("contracts"),
            },
            Outside {
                source: quality_core::paths::resolve(&parent.join("tool.toml")),
                relative: PathBuf::from("tool.toml"),
            },
        ]
    );

    let abs = parent.to_string_lossy().into_owned();
    for (value, needle) in [
        ("contracts", "inside the project root"),
        (abs.as_str(), "not an absolute path"),
        ("../../escape", "at most one leading '..'"),
        ("..", "parent directory itself"),
        ("../missing", "does not exist"),
        ("../app", "resolves back inside the project root"),
        ("../Output", "reserves for its slot"),
        ("../Lua-Coverage", "reserves for its slot"),
    ] {
        let error = resolve_outside(&project, &req(&[value])).unwrap_err();
        assert!(error.contains(needle), "{value}: {error}");
    }
}
