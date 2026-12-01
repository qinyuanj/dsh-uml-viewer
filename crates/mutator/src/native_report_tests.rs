use super::*;
use quality_core::native_coverage::{NativeReports, jacoco_lines};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let serial = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let directory = crate::scratch::fixture().join(format!(
            "mutator-native-reports-{}-{serial}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        Self(quality_core::paths::resolve(&directory))
    }
    fn root(&self) -> PathBuf {
        self.0.join("host")
    }
    fn view(&self, name: &str) -> View {
        View::reused(&self.0.join(name))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(path: impl AsRef<Path>, text: &str) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
fn go_profile(source: &str, hits: usize) -> String {
    format!("mode: set\n{source}:7.1,7.9 1 {hits}\n")
}
fn jacoco(hits: usize) -> String {
    format!(
        "<report><package name=\"p\"><sourcefile name=\"Foo.java\">\
         <line nr=\"7\" ci=\"{hits}\" cb=\"0\"/></sourcefile></package></report>"
    )
}
fn selected_lines(coverage: &Coverage, root: &Path, file: &Path) -> Option<BTreeSet<usize>> {
    covered_lines(
        coverage,
        root,
        file,
        &quality_core::paths::posix(&relative(root, file)),
    )
}

#[test]
fn module_scoped_go_and_java_reports_ignore_sibling_contamination() {
    for language in [Language::Go, Language::Java] {
        let fixture = Fixture::new();
        let root = fixture.root();
        let marker = if language == Language::Go {
            "go.mod"
        } else {
            "pom.xml"
        };
        put(root.join("a").join(marker), "");
        put(root.join("b").join(marker), "");
        let file_a = if language == Language::Go {
            root.join("a/src/foo.go")
        } else {
            root.join("a/src/main/java/p/Foo.java")
        };
        put(&file_a, "source");
        let view = fixture.view("copy");
        let base = copies::report_path(&view, Path::new(""));
        if language == Language::Go {
            put(
                base.join("a/target/coverage/go/coverage.out"),
                &go_profile("src/foo.go", 0),
            );
            put(
                base.join("b/target/coverage/go/coverage.out"),
                &go_profile("src/foo.go", 1),
            );
        } else {
            put(base.join("a/target/site/jacoco/jacoco.xml"), &jacoco(0));
            put(base.join("b/target/site/jacoco/jacoco.xml"), &jacoco(1));
        }
        let mut coverage = Coverage::default();
        if language == Language::Go {
            coverage.native = Some(NativeReports::load(&base).unwrap());
        } else {
            coverage.java = Some(jacoco_lines(&base));
        }
        merge_module_native(&mut coverage, &view, &root, &root.join("a"), language).unwrap();
        assert_eq!(
            selected_lines(&coverage, &root, &file_a),
            Some(BTreeSet::new())
        );
    }
}

#[test]
fn custom_native_rebases_go_keys_and_handles_missing_module_reports() {
    let fixture = Fixture::new();
    let root = fixture.root();
    put(root.join("go.mod"), "module example.com/app\n");
    let go = root.join("src/foo.go");
    put(&go, "source");
    let view = fixture.view("copy");
    let base = copies::report_path(&view, Path::new(""));
    put(
        base.join("target/coverage/go/coverage.out"),
        &go_profile(&quality_core::paths::posix(&base.join("src/foo.go")), 1),
    );
    put(base.join("coverage/lcov.info"), "");
    let mut coverage = Coverage::default();
    assert_eq!(
        collect_custom_native(&root, std::slice::from_ref(&go), &mut coverage, &view),
        Ok(())
    );
    assert_eq!(
        selected_lines(&coverage, &root, &go),
        Some(BTreeSet::from([7]))
    );

    // Root source does not borrow a subpackage with the same basename.
    let root_source = root.join("foo.go");
    put(&root_source, "source");
    put(
        base.join("target/coverage/go/coverage.out"),
        &format!(
            "{}{}",
            go_profile("example.com/app/sub/foo.go", 0),
            go_profile(&quality_core::paths::posix(&base.join("foo.go")), 1)
        ),
    );
    let mut scoped = Coverage::default();
    merge_module_native(&mut scoped, &view, &root, &root, Language::Go).unwrap();
    assert_eq!(
        selected_lines(&scoped, &root, &root_source),
        Some(BTreeSet::from([7]))
    );
    assert_eq!(
        selected_lines(&scoped, &root, &root.join("other/foo.go")),
        None
    );
}
