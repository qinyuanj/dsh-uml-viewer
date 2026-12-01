use edn::Value;
use std::path::PathBuf;

const LOOSE: &str = "{:namespace \"demo.loose\" :forms [{:id \"defn/a\" :killed 2 :survived 0}]}\n";
const NESTED: &str =
    "{:namespace \"demo.nested\" :forms [{:id \"defn/b\" :killed 1 :survived 1}]}\n";
const IR: &str = r#"{:hierarchical true :prefix "demo" :classes [{:id :demo :ns "demo"} {:id :demo.loose :ns "demo.loose"} {:id :demo.nested :ns "demo.nested"}]}"#;

fn project(prefix: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("dsh-{prefix}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".metrics/mutate")).unwrap();
    std::fs::write(root.join(".metrics/crap.edn"), "{:entries []}\n").unwrap();
    std::fs::write(root.join(".metrics/dry.edn"), "{:candidates []}\n").unwrap();
    root
}

#[test]
fn cli_and_resident_discover_nested_snapshots_with_identical_geometry() {
    let nested = project("snap-nested");
    std::fs::write(nested.join(".metrics/mutate/loose.edn"), LOOSE).unwrap();
    std::fs::create_dir_all(nested.join(".metrics/mutate/crate")).unwrap();
    std::fs::write(nested.join(".metrics/mutate/crate/nested.edn"), NESTED).unwrap();

    let cli = scene::cli::load_snapshots(&nested);
    let (resident, _) = viewer_session::metrics::snapshot(&nested);
    let paths = |xs: &[scene::Snapshot]| xs.iter().map(|s| s.path.clone()).collect::<Vec<_>>();
    assert_eq!(paths(&cli), paths(&resident));
    assert_eq!(4, cli.len());

    let flat = project("snap-flat");
    std::fs::write(flat.join(".metrics/mutate/loose.edn"), LOOSE).unwrap();
    std::fs::write(flat.join(".metrics/mutate/nested.edn"), NESTED).unwrap();
    let doc = scene::ir::read_document(IR).unwrap();
    let compile = |xs: &[scene::Snapshot]| {
        edn::encode(&scene::document::compile_view(
            &doc,
            xs,
            &[],
            &Value::Map(vec![]),
        ))
        .unwrap()
    };
    assert_eq!(
        compile(&scene::snapshots::load_snapshots(&flat)),
        compile(&cli)
    );
}
