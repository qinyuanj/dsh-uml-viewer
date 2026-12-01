use edn::record::{get, seq};
use edn::{Value, parse};
use scene::Snapshot;
use scene::document::{self, ViewState};

fn kw(s: &str) -> Value {
    Value::keyword(s)
}

fn load(text: &str) -> ViewState {
    document::new_state(
        scene::ir::read_document(text).unwrap(),
        Some(Value::String("one".into())),
        None,
        None,
        &[],
        None,
    )
}

#[test]
fn policy_relation_kinds_control_the_compiled_dependency_chain() {
    for (scanned, kind, on_chain) in [
        ("dependency", "association", false),
        ("dependency", "inheritance", false),
        ("association", "dependency", true),
    ] {
        let state = load(&format!(
            "{{:hierarchical true :classes [{{:id :a}} {{:id :b}} {{:id :c}}] \
             :edges [{{:from :a :to :b :kind :dependency}} \
                     {{:from :b :to :c :kind :{scanned}}}] \
             :edge-kinds {{[:b :c] :{kind}}}}}"
        ));
        let selected = parse("{:kind :class :id :a}").unwrap();
        let highlight = scene::Highlight::new(&state.scene, Some(&selected), None);
        let edges = seq(get(&state.scene, "edges"));
        let edge = |from: &str| {
            edges
                .iter()
                .find(|e| get(e, "from") == Some(&kw(from)))
                .unwrap()
        };
        assert!(highlight.on_chain(edge("a")));
        assert_eq!(Some(&kw(kind)), get(edge("b"), "kind"));
        assert_eq!(on_chain, highlight.on_chain(edge("b")));
        assert_eq!(!on_chain, highlight.dimmed(&kw("c")));
    }
}

#[test]
fn reload_retains_valid_scene_and_prunes_vanished_focus_and_detail() {
    let first = r#"{:hierarchical true :classes [{:id :alpha.deep.parser} {:id :alpha.other} {:id :beta.parser}] :edges []}"#;
    let doc = scene::ir::read_document(first).unwrap();
    let mut state = document::new_state(
        doc,
        Some(Value::String("one".into())),
        Some(&[kw("alpha"), kw("deep")]),
        None,
        &[],
        None,
    );
    state.cam_x = 71.0;
    state.zoom = 1.7;
    state.selected = Some(parse("{:kind :class :id :alpha.deep.parser}").unwrap());
    state.detail_id = Some(kw("alpha.deep.parser"));

    let (unchanged, changed, _) = document::reload(&state, first, state.mtime.clone(), &[], None);
    assert!(!changed);
    assert_eq!(state.scene, unchanged.scene);

    let (retained, accepted, err) =
        document::reload(&state, "{", Some(Value::String("bad".into())), &[], None);
    assert!(!accepted && err.is_some() && retained.scene == state.scene);

    let reduced = first.replace("{:id :alpha.deep.parser} ", "");
    let (ancestor, reloaded, _) = document::reload(
        &state,
        &reduced,
        Some(Value::String("two".into())),
        &[],
        Some(Value::String("m2".into())),
    );
    assert!(reloaded);
    assert_eq!(vec![kw("alpha")], ancestor.focus);
    assert!(ancestor.selected.is_none() && ancestor.detail_id.is_none());
    assert_eq!((71.0, 1.7), (ancestor.cam_x, ancestor.zoom));
}

#[test]
fn metric_reload_proposals_and_drilled_package_title() {
    let fixture = r#"{:packages [{:label "P" :classes [{:id :calc :ns "calc.util" :ops [{:name "M.clamp" :text "sig"}]}]}]}"#;
    let snap = |v: i64| {
        vec![Snapshot::new(
            ".metrics/crap.edn",
            &format!(
                "{{:entries [{{:namespace \"calc.util\" :name \"f\" :complexity {v} :crap {v}}}]}}"
            ),
            Value::String(v.to_string()),
        )]
    };
    let s1 = document::new_state(
        scene::ir::read_document(fixture).unwrap(),
        Some(Value::String("ir".into())),
        None,
        None,
        &snap(1),
        Some(Value::String("m1".into())),
    );
    let (s2, changed, _) = document::reload(
        &s1,
        fixture,
        Some(Value::String("ir".into())),
        &snap(9),
        Some(Value::String("m2".into())),
    );
    assert!(changed);
    assert_eq!(
        Some(9.0),
        edn::record::num(
            get(
                get(&seq(get(&s2.scene, "classes"))[0], "crap").unwrap(),
                "mu"
            )
            .unwrap()
        )
    );

    let doc = scene::ir::read_document(
        r#"{:hierarchical true :prefix "x" :classes [{:id :a.b.c :name "C" :ns "x.a.b.c"}] :edges [] :proposals [{:id :split :name "Split" :layers [{:id :core :label "Core" :nses [:a.b.c]}]}]}"#,
    )
    .unwrap();
    assert_eq!(1, scene::proposals(&doc).len());
    let view = document::compile_view(&doc, &[], &[kw("a"), kw("b")], &Value::Map(vec![]));
    assert_eq!(
        Some(&Value::String("a.b".into())),
        get(get(&view, "diagram").unwrap(), "title")
    );
    assert_eq!(
        Some(&Value::String("b".into())),
        get(&seq(get(&view, "packages"))[0], "label")
    );
}

#[test]
fn mail_display_and_context_commands() {
    struct B;
    impl document::MailBoundary for B {
        fn resolve(&self, p: &str, _root: Option<&str>) -> String {
            p.into()
        }
        fn canonical(&self, p: &str) -> String {
            p.into()
        }
        fn load(&self, p: &str) -> Option<ViewState> {
            let text = r#"{:hierarchical true :title "Tree" :classes [{:id :source} {:id :other}] :edges []}"#;
            let mut s = document::new_state(
                scene::ir::read_document(text).unwrap(),
                Some(Value::String("m1".into())),
                None,
                None,
                &[],
                None,
            );
            s.path = Some(p.into());
            Some(s)
        }
    }
    let display = |s: &ViewState, path: &str, id: i64| {
        document::apply_mail(
            s,
            &parse(&format!("{{:id {id} :op :display :path \"{path}\"}}")).unwrap(),
            &B,
        )
    };
    let mut current = document::MailBoundary::load(&B, "a.edn").unwrap();
    current.zoom = 2.5;
    current.cam_x = 33.0;
    let same = display(&current, "a.edn", 1);
    assert!(!same.fit_pending && same.zoom == 2.5 && same.cam_x == 33.0);
    assert!(display(&current, "b.edn", 2).fit_pending);

    let waiting = document::waiting_state(Some("a.edn".into()), 0);
    assert!(display(&waiting, "a.edn", 1).fit_pending);

    let ctx = document::apply_mail(
        &current,
        &parse("{:id 3 :op :context :context :proposal :proposal-id :p :name \"N\"}").unwrap(),
        &B,
    );
    assert_eq!(3, ctx.mail_seen);
    assert_eq!(current.revision, ctx.revision);
    assert!(ctx.discussion_context.is_some());
}
