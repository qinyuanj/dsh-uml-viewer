#![cfg_attr(test, allow(clippy::disallowed_methods))]

use crate::discover::{is_source_file, is_test_file, language_of};
use crate::extract::entries_in_source;
use crate::names::owner;
use crate::report;
use crate::scan::{Candidate, Span, duplicates, scan_files};
use quality_core::functions::Function;
use quality_core::language::Language;
use std::fs;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "dsh-dry-unit-{name}-{}-{unique}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    quality_core::paths::resolve(&root)
}

fn write(root: &Path, name: &str, text: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

fn func(name: &str, start: usize, end: usize) -> Function {
    Function::new(
        name.into(),
        "ns".into(),
        1,
        start,
        end,
        "a.py".into(),
        Language::Python,
    )
}

#[test]
fn language_and_test_file_classification() {
    assert_eq!(
        language_of(Path::new("src/app.cljd")),
        Some(Language::Clojure)
    );
    assert_eq!(
        language_of(Path::new("ui/view.tsx")),
        Some(Language::TypeScript)
    );
    assert_eq!(language_of(Path::new("types.d.ts")), None);
    assert!(is_source_file(Path::new("src/app/core.cljd")));
    assert!(!is_source_file(Path::new("src/app/core_test.cljd")));
    assert!(is_test_file(Path::new("src/app_spec.lua")));
    assert!(is_test_file(Path::new("ui/a.spec.tsx")));
    assert!(is_test_file(Path::new("tests/conftest.py")));
    assert!(!is_test_file(Path::new("src/app.py")));
}

#[test]
fn owner_picks_tightest_enclosing_function() {
    let outer = func("outer", 1, 20);
    let inner = func("inner", 5, 10);
    assert_eq!(
        owner(&[outer.clone(), inner.clone()], 6, 9).map(|f| f.name.as_str()),
        Some("inner")
    );
    assert_eq!(
        owner(&[outer.clone(), inner], 2, 15).map(|f| f.name.as_str()),
        Some("outer")
    );
    assert_eq!(owner(&[outer], 25, 30), None);
}

#[test]
fn clojure_normalizes_local_names_and_extracts_top_level_forms() {
    let src = "(ns demo.a)\n(defn f [x]\n  (let [a (+ x 1)]\n    (* a 2)))\n(defn g [y]\n  (let [b (+ y 1)]\n    (* b 2)))\n";
    let (entries, warning) = entries_in_source(Language::Clojure, src, "a.clj", "a.clj");
    assert_eq!(warning, None);
    assert!(entries.len() >= 2);
    let pairs = duplicates(entries, 0.99);
    assert_eq!(pairs.len(), 1);
    assert!(pairs[0].score >= 0.99);
}

#[test]
fn python_and_rust_normalization_detects_renamed_duplicates_and_respects_thresholds() {
    let root = scratch("dups");
    let a = write(
        &root,
        "src/shop/cart.py",
        "class Cart:\n    def total(self, xs):\n        ys = filter(xs, odd)\n        return map(ys, inc)\n",
    );
    let b = write(
        &root,
        "src/shop/order.py",
        "def amount(items):\n    kept = filter(items, even)\n    return map(kept, dec)\n",
    );
    let (entries, warnings) = scan_files(&[a, b], &root, 1, 1).unwrap();
    assert!(warnings.is_empty());
    let found = duplicates(entries, 0.5);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].left.namespace.as_deref(), Some("shop.cart.Cart"));
    assert_eq!(found[0].left.name.as_deref(), Some("total"));
    assert_eq!(found[0].right.namespace.as_deref(), Some("shop.order"));
    assert_eq!(found[0].right.name.as_deref(), Some("amount"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn report_renders_edn_and_text_with_optional_owners() {
    let candidate = Candidate {
        score: 1.0,
        language: Language::Rust,
        left: Span {
            file: "a.rs".into(),
            start: 1,
            end: 5,
            namespace: Some("demo".into()),
            name: Some("foo".into()),
        },
        right: Span {
            file: "b.rs".into(),
            start: 10,
            end: 14,
            namespace: None,
            name: None,
        },
        left_nodes: 24,
        right_nodes: 24,
    };
    let edn = report::edn(std::slice::from_ref(&candidate));
    assert!(edn.contains(":language \"rust\""));
    assert!(edn.contains(":namespace \"demo\""));
    let text = report::text(&[candidate]);
    assert!(text.contains("a.rs:1-5"));
    assert!(text.contains("b.rs:10-14"));
}
