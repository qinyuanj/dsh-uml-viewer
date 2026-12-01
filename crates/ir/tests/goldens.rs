use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn generate(fixture: &str, output: &Path) -> std::process::ExitCode {
    let root = repo().join(fixture);
    let args: Vec<OsString> = [
        "--root",
        root.to_str().unwrap(),
        "--policy",
        "policy.edn",
        "--output",
        output.to_str().unwrap(),
    ]
    .iter()
    .map(OsString::from)
    .collect();
    ir::run(&args)
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "uml-ir-test-{tag}-{}-{}.edn",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn parsed(path: &Path) -> edn::Value {
    edn::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn items(document: &edn::Value, key: &str) -> Vec<edn::Value> {
    edn::record::seq(edn::record::get(document, key)).to_vec()
}

fn touches(item: &edn::Value, ids: &[edn::Value]) -> bool {
    ["id", "from", "to"]
        .iter()
        .any(|k| edn::record::get(item, k).is_some_and(|v| ids.contains(v)))
}

fn filtered(document: &edn::Value, key: &str, keep: impl Fn(&edn::Value) -> bool) -> edn::Value {
    let edn::Value::Map(entries) = document else {
        panic!("not a map")
    };
    let kept: Vec<edn::Value> = items(document, key).into_iter().filter(keep).collect();
    edn::Value::Map(
        entries
            .iter()
            .map(|(k, v)| {
                if *k == edn::Value::keyword(key) {
                    (k.clone(), edn::Value::Vector(kept.clone()))
                } else {
                    (k.clone(), v.clone())
                }
            })
            .collect(),
    )
}

fn assert_same_items(want: &[edn::Value], got: &[edn::Value]) {
    let mut rest = got.to_vec();
    for item in want {
        let at = rest
            .iter()
            .position(|g| g == item)
            .unwrap_or_else(|| panic!("missing {item:?}"));
        rest.remove(at);
    }
    assert!(rest.is_empty(), "unexpected {rest:?}");
}

#[test]
fn lua_typescript_python_and_rust_fixtures_match_goldens_and_are_stable() {
    for (fixture, golden) in [
        ("lua-fixture", "fixtures/jvm-goldens/lua.ir.edn"),
        (
            "typescript-fixture",
            "fixtures/jvm-goldens/typescript.ir.edn",
        ),
        ("python-fixture", "fixtures/jvm-goldens/python.ir.edn"),
    ] {
        let scratch = Scratch::new(fixture);
        assert_eq!(
            generate(fixture, &scratch.0),
            std::process::ExitCode::SUCCESS
        );
        assert_eq!(
            parsed(&scratch.0),
            parsed(&repo().join(golden)),
            "{fixture}"
        );
    }

    // Determinism + Lua crapper namespace parity.
    let s1 = Scratch::new("stable-1");
    let s2 = Scratch::new("stable-2");
    assert_eq!(
        generate("lua-fixture", &s1.0),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(
        generate("lua-fixture", &s2.0),
        std::process::ExitCode::SUCCESS
    );
    assert_eq!(std::fs::read(&s1.0).unwrap(), std::fs::read(&s2.0).unwrap());

    // Rust golden + cfg platform modules.
    let rust_out = Scratch::new("rust");
    assert_eq!(
        generate("rust-fixture", &rust_out.0),
        std::process::ExitCode::SUCCESS
    );
    let platform = [
        edn::parse(":rust.console").unwrap(),
        edn::parse(":rust.signals").unwrap(),
    ];
    let doc = parsed(&rust_out.0);
    let golden = parsed(&repo().join("fixtures/jvm-goldens/rust.ir.edn"));
    let edges: Vec<_> = items(&doc, "edges")
        .into_iter()
        .filter(|e| !touches(e, &platform))
        .collect();
    assert_same_items(&items(&golden, "edges"), &edges);
    assert_eq!(
        filtered(&golden, "edges", |_| false),
        filtered(
            &filtered(&doc, "classes", |c| !touches(c, &platform)),
            "edges",
            |_| false
        )
    );
    let plat_classes: Vec<_> = items(&doc, "classes")
        .into_iter()
        .filter(|c| touches(c, &platform))
        .collect();
    assert_eq!(2, plat_classes.len());
}
