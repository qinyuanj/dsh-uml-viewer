use edn::Value;
use edn::record::get;

use crate::policy;

fn parse(text: &str) -> Value {
    edn::parse(text).unwrap()
}

fn assert_same(expected: &str, actual: Option<&Value>) {
    assert_eq!(parse(expected), *actual.expect("missing value"));
}

#[test]
fn bare_policy_foreign_collapse_proposals_and_edge_overrides() {
    let bare = policy::apply_policy(
        &parse("{}"),
        &parse(
            r#"{:classes [{:id :calc :name "Calc" :ns "calc" :lang :lua :file "src/calc/init.lua"}] :edges []}"#,
        ),
    );
    assert_eq!(Some(&Value::Bool(true)), get(&bare, "hierarchical"));
    assert!(get(&bare, "proposals").is_none());

    let foreign = policy::apply_policy(
        &parse("{:foreign [:socket :socket.http]}"),
        &parse(
            r#"{:classes [{:id :calc :name "Calc"} {:id :socket.http.client :foreign true} {:id :socket.udp :foreign true} {:id :unknown :foreign true}]
                :edges [{:from :calc :to :socket.http.client :kind :dependency} {:from :calc :to :socket.http.client :kind :association :note "last"} {:from :calc :to :socket.udp :kind :dependency} {:from :calc :to :unknown :kind :dependency} {:from :calc :to :calc :kind :dependency}]}"#,
        ),
    );
    assert_same(
        r#"[{:id :calc :name "Calc"} {:id :socket :name "socket" :foreign true} {:id :socket.http :name "socket.http" :foreign true}]"#,
        get(&foreign, "classes"),
    );
    assert_same(
        r#"[{:from :calc :to :socket.http :kind :association :note "last"} {:from :calc :to :socket :kind :dependency}]"#,
        get(&foreign, "edges"),
    );

    let prop = policy::apply_policy(
        &parse(
            r#"{:levels [[:calc] [:calc.io]] :proposals [{:id :plan :name "计算" :omit ["calc.old"] :layers [{:label "计算" :nses [:calc {:label "IO" :nses [calc.io]}]}]}] :omit [:calc.old] :edge-kinds {[:calc :calc.io] :association}}"#,
        ),
        &parse(
            r#"{:classes [{:id :calc :name "Calc"} {:id :calc.io.read :name "Read"}] :edges [{:from :calc :to :calc.io.read :kind :dependency} {:from :calc.io.read :to :calc :kind :dependency :violating true}]}"#,
        ),
    );
    assert_same(
        r#"[{:id :calc :name "Calc" :level 0} {:id :calc.io.read :name "Read" :level 1}]"#,
        get(&prop, "classes"),
    );
    assert_same(
        r#"[{:from :calc :to :calc.io.read :kind :dependency :violating true} {:from :calc.io.read :to :calc :kind :dependency}]"#,
        get(&prop, "edges"),
    );
    assert_same(
        r#"[{:id :plan :name "计算" :omit [:calc.old] :notice "PROPOSAL — not instantiated in code" :layers [{:id :计算 :label "计算" :nses [:calc {:id :IO :label "IO" :nses [:calc.io]}]}]}]"#,
        get(&prop, "proposals"),
    );

    let edges = policy::apply_edge_kinds(
        &[
            parse(r#"{:from :calc :to :io :kind :dependency :violating true}"#),
            parse(r#"{:from :io :to :calc :kind :dependency}"#),
        ],
        &parse("{[:io :calc] :association}"),
        &[],
    );
    assert_same(
        r#"[{:from :calc :to :io :kind :dependency :violating true} {:from :io :to :calc :kind :association}]"#,
        Some(&Value::Vector(edges)),
    );
    assert!(policy::proposal_layers(&parse("{:proposal nil}")).is_empty());
}

#[test]
fn legacy_packages_and_edge_bundling_preserve_violations() {
    let doc = policy::apply_policy(
        &parse(
            r#"{:title "Calc" :foreign [:socket] :packages [{:id :calc :label "Calc" :nses [:calc]}] :diagrams [{:title "All" :view :overview :hide-members true}]}"#,
        ),
        &parse(
            r#"{:classes [{:id :calc :name "Calc"} {:id :orphan :name "Orphan"} {:id :socket.http :foreign true}] :edges [{:from :calc :to :orphan :kind :dependency} {:from :calc :to :socket.http :kind :dependency}]}"#,
        ),
    );
    assert!(get(&doc, "diagrams").is_some());

    let merged = policy::merge_edges(&[
        parse("{:from :a :to :b :kind :dependency :violating true}"),
        parse("{:from :a :to :b :kind :dependency}"),
    ]);
    assert_same(
        "[{:from :a :to :b :kind :dependency :violating true}]",
        Some(&merged),
    );
}
