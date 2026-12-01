use std::fs;
use std::path::{Path, PathBuf};

use edn::Value;
use serde_json::{Value as Json, json};
use viewer_session::{Action, Session, Start, targets};

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("uml-qt-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, text).unwrap();
}

fn kw(text: &str) -> Value {
    edn::parse(text).unwrap()
}

fn doc(text: &str) -> Value {
    scene::ir::read_document(text).unwrap()
}

fn files(answer: &Json) -> Vec<String> {
    answer["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_owned())
        .collect()
}

const SOURCE: &str = r#"{:hierarchical true :prefix "demo" :omit []
  :classes [{:id :api :file "src/api.rs"} {:id :core :file "src/core/lib.rs"}
            {:id :core.order :file "src/core/order.rs"} {:id :core.order.line :file "src/core/order.rs"}
            {:id :core.cart :file "src/core/cart.rs"} {:id :quil :name "quil" :foreign true}
            {:id :core.sourceless :name "Sourceless"}]
  :proposals []}"#;

#[test]
fn resolves_class_component_and_refuses_sourceless_foreign_missing_and_escaped() {
    let root = scratch("basic");
    for p in [
        "src/api.rs",
        "src/core/lib.rs",
        "src/core/order.rs",
        "src/core/cart.rs",
    ] {
        write(&root, p, "// fixture\n");
    }
    let empty = Value::Map(vec![]);
    let api = targets::quality_target_for(&doc(SOURCE), &[], &empty, &root, &kw(":api")).unwrap();
    assert_eq!(
        api,
        json!({"id": ":api", "kind": "class", "files": ["src/api.rs"]})
    );

    let clean = SOURCE.replace(r#"{:id :core.sourceless :name "Sourceless"}"#, "");
    let core = targets::quality_target_for(&doc(&clean), &[], &empty, &root, &kw(":core")).unwrap();
    assert_eq!(
        files(&core),
        ["src/core/cart.rs", "src/core/lib.rs", "src/core/order.rs"]
    );

    assert!(
        targets::quality_target_for(&doc(SOURCE), &[], &empty, &root, &kw(":core.sourceless"))
            .is_err()
    );
    assert!(targets::quality_target_for(&doc(SOURCE), &[], &empty, &root, &kw(":core")).is_err());
    assert!(targets::quality_target_for(&doc(SOURCE), &[], &empty, &root, &kw(":quil")).is_err());
    assert!(
        targets::quality_target_for(&doc(SOURCE), &[], &empty, &root, &kw(":nowhere")).is_err()
    );

    let bad = r#"{:hierarchical true :omit [] :classes [{:id :escaped :file "../outside.rs"} {:id :abs :file "C:/outside.rs"} {:id :gone :file "src/missing.rs"}] :proposals []}"#;
    for id in [":escaped", ":abs", ":gone"] {
        assert!(
            targets::quality_target_for(&doc(bad), &[], &empty, &root, &kw(id)).is_err(),
            "{id}"
        );
    }
}

#[test]
fn session_context_waiting_and_file_bound_are_enforced() {
    let root = scratch("session");
    for p in ["src/api.rs", "src/core/order.rs", "src/util.rs"] {
        write(&root, p, "// fixture\n");
    }
    write(
        &root,
        "diagram.edn",
        r#"{:hierarchical true :prefix "demo" :omit [] :levels [] :order [] :edge-kinds {} :omit-edges [] :edges []
            :classes [{:id :core.order :file "src/core/order.rs"} {:id :api :file "src/api.rs"} {:id :util :file "src/util.rs"}]
            :proposals [{:id :p-1 :name "P1" :omit [] :layers [{:id :domain :label "Domain" :nses [:core]}]}]}"#,
    );
    let waiting = Session::open(root.clone(), root.join("diagram.edn"), Start::Waiting).unwrap();
    assert!(
        targets::quality_target_json(&waiting, &kw(":api"))
            .unwrap_err()
            .contains("no diagram")
    );

    let mut session = Session::open(root.clone(), root.join("diagram.edn"), Start::Fresh).unwrap();
    assert!(targets::quality_target_json(&session, &kw(":proposal.domain")).is_err());
    session.act(
        Action::Choose(Some(kw(":p-1"))),
        &scene::events::Dims::default(),
    );
    assert_eq!(
        files(&targets::quality_target_json(&session, &kw(":proposal.domain")).unwrap()),
        ["src/core/order.rs"]
    );
    assert_eq!(
        files(&targets::quality_target_json(&session, &kw(":proposal.unassigned")).unwrap()),
        ["src/api.rs", "src/util.rs"]
    );

    let bulk = scratch("bound");
    let over = targets::QUALITY_TARGET_MAX_FILES + 1;
    let mut classes = String::new();
    for i in 0..over {
        let path = format!("src/bulk/f{i}.rs");
        write(&bulk, &path, "// x\n");
        classes.push_str(&format!("{{:id :bulk.c{i} :file \"{path}\"}} "));
    }
    let ir = format!("{{:hierarchical true :omit [] :classes [{classes}] :proposals []}}");
    assert!(
        targets::quality_target_for(&doc(&ir), &[], &Value::Map(vec![]), &bulk, &kw(":bulk"))
            .is_err()
    );
}
