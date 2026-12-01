use std::path::PathBuf;
use std::process::Output;

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

struct Project(PathBuf);

impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("uml-ir-scope-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Project(dir)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn run(&self) -> Output {
        super::binary([
            "ir".as_ref(),
            "--root".as_ref(),
            self.0.as_os_str(),
            "policy.edn".as_ref(),
            "out.edn".as_ref(),
        ])
    }
}

fn mixed_project(tag: &str) -> Project {
    let project = Project::new(tag);
    project.write(
        "policy.edn",
        "{:title \"Scope\" :hierarchical true :prefix \"app\" \
         :sources [{:lang :rust :root \"crates/lib/src\" :prefix \"app.lib\"} \
                   {:lang :typescript :root \"packages/web/src\" :prefix \"app.web\"}] \
         :levels [] :order [] :out \"out.edn\"}",
    );
    project.write(
        "uml-quality.json",
        r#"{"version":1,"standardTools":{"sourceRoots":["crates"]}}"#,
    );
    project.write(
        "crates/lib/src/lib.rs",
        "pub struct Widget { pub size: u32 }\n",
    );
    project.write(
        "packages/web/src/widget.ts",
        "export class Alpha { size = 1; }\nexport class Beta {}\n",
    );
    project.write("packages/web/src/model.ts", "export class Gamma {}\n");
    project
}

#[test]
fn uncovered_and_prefix_sibling_roots_warn_while_covered_whole_tree_and_overrides_are_silent() {
    let uncovered = mixed_project("uncovered");
    let out = uncovered.run();
    assert_eq!(Some(0), out.status.code(), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("packages/web/src")
            && err.contains("standardTools.sourceRoots")
            && !err.contains("\"crates/lib/src\""),
        "{err}"
    );

    for (tag, cfg) in [
        (
            "covered",
            Some(r#"{"version":1,"standardTools":{"sourceRoots":["crates","packages"]}}"#),
        ),
        ("absent", None),
        (
            "empty-roots",
            Some(r#"{"version":1,"standardTools":{"sourceRoots":[]}}"#),
        ),
        (
            "override",
            Some(
                r#"{"version":1,"standardTools":{"sourceRoots":["crates"]},"operations":{"crap":{"argv":["node","c.mjs"],"forwardArgs":"none","validResultExitCodes":[0],"scope":"whole-tree"},"mutate":{"argv":["node","m.mjs"],"forwardArgs":"none","validResultExitCodes":[0]}}}"#,
            ),
        ),
    ] {
        let p = mixed_project(tag);
        match cfg {
            Some(text) => p.write("uml-quality.json", text),
            None => std::fs::remove_file(p.0.join("uml-quality.json")).unwrap(),
        }
        let out = p.run();
        assert_eq!(Some(0), out.status.code(), "{tag}: {}", stderr(&out));
        assert!(
            !stderr(&out).contains("has no quality provider"),
            "{tag}: {}",
            stderr(&out)
        );
    }

    // Sibling prefix (`crates-extra`) is not covered by `crates`.
    let sib = Project::new("prefix");
    sib.write(
        "policy.edn",
        "{:title \"Scope\" :hierarchical true :prefix \"app\" \
         :sources [{:lang :rust :root \"crates/lib/src\" :prefix \"app.lib\"} \
                   {:lang :rust :root \"crates-extra/lib/src\" :prefix \"app.extra\"}] \
         :levels [] :order [] :out \"out.edn\"}",
    );
    sib.write(
        "uml-quality.json",
        r#"{"version":1,"standardTools":{"sourceRoots":["crates"]}}"#,
    );
    sib.write("crates/lib/src/lib.rs", "pub struct Widget {}\n");
    sib.write("crates-extra/lib/src/lib.rs", "pub struct Gadget {}\n");
    let err = stderr(&sib.run());
    assert!(
        err.contains("\"crates-extra/lib/src\"") && !err.contains("\"crates/lib/src\""),
        "{err}"
    );
}
