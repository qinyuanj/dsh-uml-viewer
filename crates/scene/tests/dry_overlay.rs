use edn::record::{get, local_name, num, seq};
use edn::{Value, parse};
use scene::Snapshot;

fn snap(path: &str, text: &str, mtime: i64) -> Snapshot {
    Snapshot::new(path, text, Value::Integer(mtime))
}

fn card(doc: &Value, files: &[Snapshot], id: &str) -> (Value, Option<Value>) {
    let state = scene::document::new_state(doc.clone(), None, None, None, files, None);
    let card = scene::class_card(&state, &Value::keyword(id)).expect("class");
    (card.class, card.dry)
}

fn state_of(class: &Value) -> String {
    get(get(class, "dry").expect("dry"), "state")
        .and_then(local_name)
        .unwrap_or_default()
        .to_owned()
}

const DOC: &str = r#"{:hierarchical true :prefix "uml" :classes [
  {:id :scene.overlay :ns "uml.scene.overlay" :lang :rust :file "crates/scene/src/overlay.rs"
   :ops [{:name "paint" :text "paint"} {:name "load" :text "load"}]}
  {:id :scene.card :ns "uml.scene.card" :lang :rust :file "crates/scene/src/card.rs"
   :ops [{:name "class_card" :text "class_card"}]}
  {:id :scene.dry :ns "uml.scene.dry" :lang :rust :file "crates/scene/src/dry.rs"}
  {:id :eframe :name "eframe" :foreign true :file "src/foreign.rs"}
  {:id :scene.gone :ns "uml.scene.gone" :lang :rust :file "src/missing.rs" :missing true}]}"#;

const DRY: &str = r#"{:candidates [
  {:score 0.9 :language "rust"
   :left {:file "crates/scene/src/overlay.rs" :start-line 10 :end-line 20 :namespace "scene::overlay" :name "paint"}
   :right {:file "crates/scene/src/card.rs" :start-line 30 :end-line 40 :namespace "scene::card" :name "class_card"}}
  {:score 0.82 :language "rust"
   :left {:file "crates/scene/src/overlay.rs" :start-line 50 :end-line 60 :namespace "scene::overlay" :name "load"}
   :right {:file "crates/scene/tests/thing.rs" :start-line 1 :end-line 9 :namespace "scene::tests::thing" :name "t"}}]}"#;

#[test]
fn dry_overlay_states_clusters_and_isolation_from_quality_metrics() {
    let doc = parse(DOC).unwrap();
    let files = [snap(".metrics/dry.edn", DRY, 1)];
    let (overlay, summary) = card(&doc, &files, "scene.overlay");
    assert_eq!("overlap", state_of(&overlay));
    let marker = get(&overlay, "dry").unwrap();
    assert_eq!(Some(2.0), num(get(marker, "functions").unwrap()));
    assert_eq!(Some(2.0), num(get(marker, "pairs").unwrap()));
    assert!((num(get(marker, "weakest").unwrap()).unwrap() - 0.82).abs() < 1e-9);
    assert_eq!(
        vec![Value::keyword("scene.card")],
        seq(get(marker, "others"))
    );
    assert!(get(&overlay, "crap").is_none());

    let paint = seq(get(&overlay, "ops"))
        .iter()
        .find(|o| get(o, "name").and_then(local_name) == Some("paint"))
        .unwrap();
    assert_eq!(
        Some(&Value::keyword("scene.card")),
        get(&seq(get(get(paint, "dry").unwrap(), "pairs"))[0], "class")
    );

    assert_eq!("none", state_of(&card(&doc, &files, "scene.dry").0));
    assert!(get(&card(&doc, &[], "scene.overlay").0, "dry").is_none());
    assert!(get(&card(&doc, &files, "eframe").0, "dry").is_none());
    assert!(get(&card(&doc, &files, "scene.gone").0, "dry").is_none());

    let summary = summary.unwrap();
    assert_eq!(Some(2.0), num(get(&summary, "candidates").unwrap()));
    assert_eq!(Some(2.0), num(get(&summary, "clusters").unwrap()));
    let clusters = seq(get(&summary, "cluster-list"));
    assert_eq!(2, clusters.len());
    assert_eq!(Some(0.82), num(get(&clusters[0], "weakest").unwrap()));

    let (clean, _) = card(
        &doc,
        &[snap(".metrics/dry.edn", "{:candidates []}", 1)],
        "scene.overlay",
    );
    assert_eq!("none", state_of(&clean));
}

#[test]
fn file_fallback_self_pairs_and_mutation_isolation() {
    let doc = parse(
        r#"{:hierarchical true :prefix "uml" :classes [
             {:id :scene.a :ns "uml.scene.a" :lang :rust :file "src/a.rs" :ops [{:name "f1"}]}
             {:id :scene.one :ns "uml.scene.one" :lang :rust :file "src/shared.rs"}
             {:id :scene.two :ns "uml.scene.two" :lang :rust :file "src/shared.rs"}]}"#,
    )
    .unwrap();
    let stale = r#"{:candidates [
      {:score 0.95 :left {:file "src/a.rs" :start-line 1 :end-line 6} :right {:file "src/a.rs" :start-line 9 :end-line 14}}
      {:score 0.86 :left {:file "src/shared.rs" :start-line 1 :end-line 6} :right {:file "src/a.rs" :start-line 20 :end-line 25}}]}"#;
    let (class, _) = card(
        &doc,
        &[
            snap(
                ".metrics/mutate/scene.a.edn",
                r#"{:namespace "uml.scene.a" :forms [{:id "defn/f1" :killed 2 :survived 0 :sites 2}]}"#,
                1,
            ),
            snap(".metrics/dry.edn", stale, 2),
        ],
        "scene.a",
    );
    assert_eq!("overlap", state_of(&class));
    assert_eq!(
        Some(3.0),
        num(get(get(&class, "dry").unwrap(), "functions").unwrap())
    );
    assert_eq!(
        vec![Value::keyword("scene.a")],
        seq(get(get(&class, "dry").unwrap(), "others"))
    );
    assert_eq!(Some(2.0), num(get(&class, "killed").unwrap()));
}

#[test]
fn cli_adapter_collects_crap_dry_and_nested_mutate_snapshots() {
    let root = std::env::temp_dir().join(format!("dsh-dry-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".metrics/mutate/crate")).unwrap();
    std::fs::write(root.join(".metrics/crap.edn"), "{:entries []}\n").unwrap();
    std::fs::write(root.join(".metrics/dry.edn"), "{:candidates []}\n").unwrap();
    std::fs::write(
        root.join(".metrics/mutate/a.edn"),
        "{:namespace \"a\" :forms []}\n",
    )
    .unwrap();
    std::fs::write(
        root.join(".metrics/mutate/crate/b.edn"),
        "{:namespace \"b\" :forms []}\n",
    )
    .unwrap();
    let paths: Vec<String> = scene::cli::load_snapshots(&root)
        .into_iter()
        .map(|s| s.path)
        .collect();
    assert_eq!(
        vec![
            ".metrics/crap.edn",
            ".metrics/dry.edn",
            ".metrics/mutate/a.edn",
            ".metrics/mutate/crate/b.edn"
        ],
        paths
    );
    let _ = std::fs::remove_dir_all(&root);
}
