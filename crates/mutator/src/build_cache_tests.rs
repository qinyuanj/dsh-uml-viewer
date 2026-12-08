use super::build_cache::{self, BuildCache};
use crate::{copies::View, scratch, workers::Workers};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

fn project() -> (scratch::Root, PathBuf) {
    let temporary = scratch::Root::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let project = temporary.path().join("project");
    fs::create_dir(&project).unwrap();
    (temporary, project)
}

fn cargo_target_dir(view: &View, project: &Path) -> String {
    #[cfg(windows)]
    let argv = vec!["cmd.exe".into(), "/d".into(), "/c".into(), "set".into()];
    #[cfg(not(windows))]
    let argv = vec!["/usr/bin/env".into()];
    let result = view
        .run_argv(project, project, &argv, None, Some(Duration::from_secs(30)))
        .unwrap();
    assert_eq!(result.code, 0, "{}", result.output);
    result
        .output
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once('=')?;
            k.eq_ignore_ascii_case("CARGO_TARGET_DIR")
                .then(|| v.to_owned())
        })
        .expect("CARGO_TARGET_DIR present")
}

#[test]
fn worker_build_cache_survives_slot_wipes_and_plain_view_builds_inside_copy() {
    let (_temporary, root) = project();
    let project = fs::canonicalize(&root).unwrap();
    let workers = Workers::new(&project, 2).unwrap();
    let t0 = workers.view(0).build().unwrap().directory().to_path_buf();
    let t1 = workers.view(1).build().unwrap().directory().to_path_buf();
    assert_ne!(t0, t1);
    assert_eq!(
        t0.parent().unwrap().file_name().unwrap(),
        build_cache::DIRECTORY
    );

    let marker = t0.join("marker");
    fs::write(&marker, "compiled").unwrap();
    assert_eq!(
        cargo_target_dir(&workers.view(0), &project),
        t0.to_string_lossy()
    );
    assert!(marker.exists(), "slot wipe removed shared target dir");

    let plain = View::new(&project).unwrap();
    assert!(plain.build().is_none());
    let tail: PathBuf = ["beside", "project", "target", "mutator-build"]
        .iter()
        .collect();
    assert!(PathBuf::from(cargo_target_dir(&plain, &project)).ends_with(&tail));
}

#[test]
fn previous_mutation_is_remembered_forced_and_spent() {
    let (_temporary, root) = project();
    let project = fs::canonicalize(&root).unwrap();
    let build = BuildCache::new(root.join("target-cache").join("worker-0"));
    fs::create_dir_all(build.directory()).unwrap();
    assert!(build.previous().is_none());
    build.force_previous(&project).unwrap();

    let source = project.join("source.rs");
    fs::write(&source, "original").unwrap();
    let original = SystemTime::now() - Duration::from_secs(3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(original)
        .unwrap();
    build.remember(Path::new("source.rs")).unwrap();
    assert_eq!(build.previous().as_deref(), Some(Path::new("source.rs")));
    build.force_previous(&project).unwrap();
    let forced = fs::metadata(&source).unwrap().modified().unwrap();
    assert!(forced > original + Duration::from_secs(60));
    assert!(build.previous().is_none());

    build.remember(Path::new("gone.rs")).unwrap();
    build.force_previous(&project).unwrap();
    assert!(build.previous().is_none());
}
