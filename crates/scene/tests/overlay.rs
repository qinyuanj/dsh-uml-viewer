use edn::record::{get, local_name, num, seq};
use edn::{Value, parse};
use scene::{Band, GRADE_WORST, Snapshot, metric_rating, rating};

fn snap(path: &str, text: &str, mtime: Value) -> Snapshot {
    Snapshot::new(path, text, mtime)
}

fn overlaid(doc: &Value, files: &[Snapshot]) -> Vec<Value> {
    let state = scene::document::new_state(doc.clone(), None, None, None, files, None);
    seq(get(doc, "classes"))
        .iter()
        .map(|c| {
            scene::class_card(&state, get(c, "id").unwrap())
                .unwrap()
                .class
        })
        .collect()
}

fn names(c: &Value) -> Vec<String> {
    seq(get(c, "ops"))
        .iter()
        .filter_map(|op| get(op, "name"))
        .map(|v| local_name(v).unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn joins_multi_language_metrics_and_nearest_rust_namespaces() {
    let doc = parse(
        r#"{:hierarchical true :prefix "bookwriter" :classes [
        {:id :model :ns "bookwriter.model" :lang :typescript}
        {:id :pdf :ns "bookwriter.pdf" :lang :typescript}
        {:id :rust :ns "bookwriter.rust" :lang :rust :file "src-tauri/src/lib.rs"}
        {:id :rust.main :ns "bookwriter.rust.main" :lang :rust :file "src-tauri/src/main.rs"}]}"#,
    )
    .unwrap();
    let cs = overlaid(
        &doc,
        &[
            snap(
                ".metrics/crap.edn",
                r#"{:entries [
                    {:namespace "model" :name "slugify" :complexity 2 :coverage 100 :crap 2}
                    {:namespace "pdf" :name "styled" :complexity 4 :coverage 100 :crap 4}
                    {:namespace "pdf.Layout" :name "figure" :complexity 8 :coverage 100 :crap 8}
                    {:namespace "bookwriter" :name "read_text" :complexity 1 :coverage 100 :crap 1}
                    {:namespace "bookwriter" :name "main" :complexity 1 :coverage 0 :crap 2}
                    {:namespace "bookwriter::build" :name "main" :complexity 1 :coverage nil :crap nil}]}"#,
                Value::Integer(1),
            ),
            snap(
                ".metrics/mutate/model.edn",
                r#"{:namespace "model" :forms [{:id "defn/slugify" :killed 1 :survived 0 :uncovered 0 :sites 1}]}"#,
                Value::Integer(1),
            ),
        ],
    );
    assert_eq!(Some(2.0), num(get(&cs[0], "cc").unwrap()));
    assert_eq!(Some(1.0), num(get(&cs[0], "killed").unwrap()));
    assert_eq!(Some(12.0), num(get(&cs[1], "cc").unwrap()));
    assert_eq!(Some(2.0), num(get(&cs[2], "cc").unwrap()));
    assert!(get(&cs[3], "crap").is_none());

    let rust_doc = parse(
        r#"{:hierarchical true :prefix :crate :classes [
        {:id :root :ns "root" :lang :rust} {:id :model :ns "my_model"}
        {:id :model.deep :ns "deep"} {:id :other :ns "model.deep.Exact"}]}"#,
    )
    .unwrap();
    let rcs = overlaid(
        &rust_doc,
        &[snap(
            ".metrics/crap.edn",
            r#"{:entries [{:namespace "my_model" :name "a" :complexity 1 :crap 1}
                {:namespace "model" :name "b" :complexity 2 :crap 2}
                {:namespace "model::deep::Child" :name "c" :complexity 3 :crap 3}
                {:namespace "model.deep.Exact" :name "d" :complexity 4 :crap 4}
                {:namespace "crate" :name "e" :complexity 5 :crap 5}]}"#,
            Value::Integer(1),
        )],
    );
    let ccs: Vec<f64> = rcs
        .iter()
        .map(|c| num(get(c, "cc").unwrap()).unwrap())
        .collect();
    assert_eq!(vec![5.0, 3.0, 3.0, 4.0], ccs);
}

#[test]
fn newer_mutation_stamp_wins_lua_private_forms_and_ovals_stay_unpainted() {
    let doc =
        parse(r#"{:hierarchical true :classes [{:id :config :ns "demo.my_config"}]}"#).unwrap();
    let cs = overlaid(
        &doc,
        &[
            snap(
                ".metrics/mutate/a.edn",
                r#"{:namespace "demo.my_config" :forms [{:id "defn/new" :killed 7}]}"#,
                Value::String("1700000200:0:42".into()),
            ),
            snap(
                ".metrics/mutate/z.edn",
                r#"{:source "src/demo/my_config.lua" :forms [{:id "defn/old" :killed 1}]}"#,
                Value::String("1700000100:999999999:42".into()),
            ),
        ],
    );
    assert_eq!(Some(7.0), num(get(&cs[0], "killed").unwrap()));
    assert_eq!(vec!["new"], names(&cs[0]));

    let lua_doc = parse(r#"{:hierarchical true :classes [{:id :calc :ns "calc.util" :ops [{:name "M.clamp" :text "authored"}]}]}"#).unwrap();
    let cs = overlaid(
        &lua_doc,
        &[
            snap(
                ".metrics/crap.edn",
                r#"{:entries [{:namespace "calc.util" :name "M.clamp" :complexity 2 :coverage 83.3333 :crap 3}]}"#,
                Value::Integer(1),
            ),
            snap(
                ".metrics/mutate/calc.edn",
                r#"{:namespace "calc.util" :forms [{:id "defn/M.clamp" :killed 4 :survived 1 :uncovered 2} {:id "defn-/between" :killed 1 :survived 0 :sites 0}]}"#,
                Value::Integer(1),
            ),
        ],
    );
    assert_eq!(Some(5.0), num(get(&cs[0], "killed").unwrap()));
    assert_eq!(
        Some(&Value::Bool(true)),
        get(&seq(get(&cs[0], "ops"))[1], "private")
    );

    let oval_doc = scene::ir::read_document(r#"{:diagrams [{:packages [{:label "P" :classes [{:id :a :ns "a" :crap 2 :killed 1 :survived 0} {:id :b :ns "b" :shape :oval}]}]}]}"#).unwrap();
    let view = scene::document::compile_view(
        &oval_doc,
        &[snap(
            ".metrics/crap.edn",
            r#"{:entries [{:namespace "b" :name "f" :complexity 5 :crap 5}]}"#,
            Value::Integer(1),
        )],
        &[],
        &Value::Map(vec![]),
    );
    assert!(get(&seq(get(&view, "classes"))[1], "crap").is_none());
}

#[test]
fn class_and_metric_ratings_compute_bands_and_grades() {
    let good = rating(&parse("{:crap {:mu 2} :killed 10 :survived 0}").unwrap());
    assert_eq!(
        (good.crap, good.mutation, good.band(), good.grade()),
        (Band::Green, Band::Green, Band::Green, Some(10.0))
    );
    let fair = rating(&parse("{:crap {:mu 10} :killed 17 :survived 3}").unwrap());
    assert_eq!(
        (fair.crap, fair.mutation, fair.band()),
        (Band::Yellow, Band::Yellow, Band::Yellow)
    );
    assert!((fair.grade().unwrap() - 5.5).abs() < 1e-9);
    let bare = rating(&parse("{}").unwrap());
    assert!(bare.missing && bare.band() == Band::Red && bare.class_grade() == Some(GRADE_WORST));
    assert!(rating(&parse("{:crap {:mu 2}}").unwrap()).missing);

    let m = metric_rating(Some(10.0), Some(3.0), Some(1.0), Some(0.0));
    assert_eq!(
        (m.crap_grade, m.kill_ratio, m.mutation_grade, m.grade),
        (7.75, Some(0.75), 1.0, Some(4.375))
    );
    assert_eq!(
        metric_rating(None, Some(9.0), None, Some(1.0)).kill_ratio,
        Some(0.9)
    );
}
