#![cfg_attr(test, allow(clippy::disallowed_methods))]
use super::{
    Exclusions, Slot, copy_failure, copy_tree, hidden_paths, is_cargo_test_command, runs_javascript,
};
use crate::scratch;
#[cfg(windows)]
use std::process::Command;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn scratch_project() -> (scratch::Root, PathBuf) {
    let temporary = scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let project = temporary.path().join("project");
    fs::create_dir(&project).unwrap();
    (temporary, project)
}

fn junction(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let status = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .status()
            .unwrap();
        assert!(status.success());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
}

fn copy(project: &Path, command: &str) -> std::io::Result<PathBuf> {
    let destination = project.with_file_name("copy");
    fs::create_dir(&destination)?;
    copy_tree(
        project,
        &destination,
        &Exclusions::project(project, command),
    )?;
    Ok(destination)
}

#[test]
fn links_hidden_dirs_and_command_classification() {
    let (temporary, project) = scratch_project();
    fs::create_dir(project.join("src")).unwrap();
    fs::write(project.join("src/lib.rs"), b"pub fn one() {}\n").unwrap();
    fs::write(project.join(".gitignore"), b"generated/\n").unwrap();
    fs::create_dir(project.join("generated")).unwrap();
    fs::write(project.join("generated/keep.txt"), b"output").unwrap();
    let dangling = temporary.path().join("never-built");
    fs::create_dir(&dangling).unwrap();
    junction(&project.join("src").join("gone"), &dangling);
    fs::remove_dir(&dangling).unwrap();

    assert_eq!(hidden_paths(&project), vec![project.join("generated")]);
    let copied = copy(&project, "cargo test").unwrap();
    assert_eq!(
        fs::read(copied.join("src/lib.rs")).unwrap(),
        b"pub fn one() {}\n"
    );
    assert!(!copied.join("src/gone").exists());
    assert!(copied.join("generated").is_dir());
    assert_eq!(fs::read_dir(copied.join("generated")).unwrap().count(), 0);

    let outside = temporary.path().join("outside");
    fs::create_dir(&outside).unwrap();
    junction(&project.join("bridge"), &outside);
    fs::remove_dir_all(&copied).unwrap();
    let error = copy(&project, "cargo test").expect_err("real junction refused");
    assert!(error.to_string().contains("linked directory"), "{error}");

    assert!(is_cargo_test_command("cargo test"));
    assert!(is_cargo_test_command(crate::rust_suite::RUN));
    assert!(!is_cargo_test_command("npm test"));
    assert!(runs_javascript("npm test"));
    assert!(!runs_javascript("cargo test"));

    let crate::copies::Failure::Unavailable(text) = copy_failure(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "denied",
    )) else {
        panic!("expected Unavailable");
    };
    assert!(text.starts_with("Copy isolation cannot") && text.contains("denied"));
}

#[test]
fn incremental_slot_reset_restores_modified_files_and_cleans_extras() {
    let (temporary, project) = scratch_project();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::create_dir_all(project.join("target")).unwrap();
    fs::write(project.join("src/keep.rs"), b"pub fn keep() {}\n").unwrap();
    fs::write(project.join("src/edit.rs"), b"pub fn edit() { 1 }\n").unwrap();
    fs::write(project.join("target/ignored.txt"), b"ignored").unwrap();

    let slot_dir = temporary.path().join("slot");
    fs::create_dir(&slot_dir).unwrap();
    let slot = Slot::reused(&slot_dir);

    slot.copy(&project, "cargo test", None).unwrap();
    let copy_root = slot.project_root();
    let keep_mtime = fs::metadata(copy_root.join("src/keep.rs"))
        .unwrap()
        .modified()
        .unwrap();

    let edit_copy = copy_root.join("src/edit.rs");
    let orig_mtime = fs::metadata(&edit_copy).unwrap().modified().unwrap();
    fs::write(&edit_copy, b"pub fn edit() { 9 }\n").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&edit_copy)
        .unwrap()
        .set_modified(orig_mtime)
        .unwrap();
    fs::write(copy_root.join("stray.txt"), b"leak").unwrap();
    fs::write(copy_root.join("target/created.txt"), b"leak").unwrap();
    fs::write(slot_dir.join("beside/sibling-leak"), b"leak").unwrap();

    slot.copy(&project, "cargo test", None).unwrap();
    assert_eq!(
        fs::read(copy_root.join("src/edit.rs")).unwrap(),
        b"pub fn edit() { 1 }\n"
    );
    assert_eq!(
        fs::metadata(copy_root.join("src/keep.rs"))
            .unwrap()
            .modified()
            .unwrap(),
        keep_mtime
    );
    assert!(!copy_root.join("stray.txt").exists());
    assert!(!copy_root.join("target/created.txt").exists());
    assert!(!slot_dir.join("beside/sibling-leak").exists());
}
