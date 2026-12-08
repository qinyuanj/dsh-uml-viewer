use edn::Value;
use scene::targets::{Kind, Target, resolve};

fn doc(text: &str) -> Value {
    scene::ir::read_document(text).unwrap()
}

fn kw(text: &str) -> Value {
    edn::parse(text).unwrap()
}

fn extra(proposal: Option<&str>) -> Value {
    match proposal {
        Some(id) => Value::Map(vec![(Value::keyword("proposal-id"), kw(id))]),
        None => Value::Map(vec![]),
    }
}

fn members(target: &Target) -> Vec<String> {
    let mut ids: Vec<String> = target.members.iter().map(|m| m.id.clone()).collect();
    ids.sort();
    ids
}

const SOURCE: &str = r#"{:hierarchical true :prefix "demo" :omit [:hidden]
  :classes [{:id :main :file "src/main.rs"} {:id :core :file "src/core/lib.rs"}
            {:id :core.order :file "src/core/order.rs"} {:id :core.order.line :file "src/core/order.rs"}
            {:id :core.extra :file "src/core/extra.rs"} {:id :core-extra :file "src/core-extra/x.rs"}
            {:id :hidden :file "src/hidden.rs"} {:id :hidden.child :file "src/hidden/child.rs"}
            {:id :quil :name "quil" :foreign true}]}"#;

const PROPOSAL: &str = r#"{:hierarchical true :prefix "demo" :omit []
  :classes [{:id :core.order :file "src/core/order.rs"} {:id :core.order.total :file "src/core/order.rs"}
            {:id :core.cart :file "src/core/cart.rs"} {:id :api :file "src/api.rs"}
            {:id :api.handler :file "src/api/handler.rs"} {:id :util :file "src/util.rs"}
            {:id :other :file "src/other.rs"}]
  :proposals [{:id :p-1 :name "P1" :omit [:other]
               :layers [{:id :domain :label "Domain"
                         :nses [:core {:id :orders :label "Orders" :nses [:api]}]}
                        {:id :io :label "IO" :nses [:core.cart]}]}]}"#;

#[test]
fn resolves_source_classes_components_and_refuses_omitted_or_foreign() {
    let s = doc(SOURCE);
    let main = resolve(&s, &[], &extra(None), &kw(":main")).unwrap();
    assert_eq!(
        (main.kind, members(&main)),
        (Kind::Class, vec![":main".into()])
    );

    let core = resolve(&s, &[], &extra(None), &kw(":core")).unwrap();
    assert_eq!(core.kind, Kind::Component);
    assert_eq!(
        members(&core),
        [":core", ":core.extra", ":core.order", ":core.order.line"]
    );
    let sibling = resolve(&s, &[], &extra(None), &kw(":core-extra")).unwrap();
    assert_eq!(
        (sibling.kind, members(&sibling)),
        (Kind::Class, vec![":core-extra".into()])
    );

    let nested = resolve(&s, &[], &extra(None), &kw(":core.order")).unwrap();
    assert_eq!(
        (nested.kind, members(&nested)),
        (
            Kind::Component,
            vec![":core.order".into(), ":core.order.line".into()]
        )
    );

    for bad in [":hidden", ":hidden.child", ":quil", ":nowhere"] {
        assert!(resolve(&s, &[], &extra(None), &kw(bad)).is_err(), "{bad}");
    }
}

#[test]
fn resolves_proposal_layers_nested_groups_unassigned_and_focus_override() {
    let p = doc(PROPOSAL);
    let domain = resolve(&p, &[], &extra(Some(":p-1")), &kw(":proposal.domain")).unwrap();
    assert_eq!(
        members(&domain),
        [":api", ":core.cart", ":core.order", ":core.order.total"]
    );
    assert_eq!(
        members(&resolve(&p, &[], &extra(Some(":p-1")), &kw(":proposal.io")).unwrap()),
        [":core.cart"]
    );
    assert_eq!(
        members(&resolve(&p, &[], &extra(Some(":p-1")), &kw(":orders")).unwrap()),
        [":api"]
    );
    assert_eq!(
        members(&resolve(&p, &[], &extra(Some(":p-1")), &kw(":proposal.unassigned")).unwrap()),
        [":util"]
    );
    assert_eq!(
        resolve(&p, &[], &extra(Some(":p-1")), &kw(":api"))
            .unwrap()
            .kind,
        Kind::Class
    );

    assert!(resolve(&p, &[], &extra(Some(":p-1")), &kw(":other")).is_err());
    assert!(resolve(&p, &[], &extra(Some(":p-1")), &kw(":api.handler")).is_err());
    assert!(resolve(&p, &[], &extra(None), &kw(":proposal.domain")).is_err());

    let focused = resolve(&p, &[kw(":core")], &extra(Some(":p-1")), &kw(":core.order")).unwrap();
    assert_eq!(members(&focused), [":core.order", ":core.order.total"]);
}
