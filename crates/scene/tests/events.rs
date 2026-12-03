use edn::record::{get, local_name};
use edn::{Value, parse};
use scene::document::{self, ViewState};
use scene::events::{self, Dims};

fn kw(s: &str) -> Value {
    Value::keyword(s)
}

fn tree() -> ViewState {
    document::new_state(
        scene::ir::read_document(
            r#"{:hierarchical true :title "Tree" :classes [{:id :source} {:id :source.lua} {:id :source.lua.parser} {:id :other}] :edges []}"#,
        )
        .unwrap(),
        Some(Value::String("one".into())),
        None,
        None,
        &[],
        None,
    )
}

fn ids(s: &ViewState) -> Vec<String> {
    edn::record::seq(get(&s.scene, "classes"))
        .iter()
        .map(|c| {
            local_name(get(c, "id").unwrap())
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

fn dims() -> Dims {
    Dims {
        window_w: 1500.0,
        window_h: 900.0,
        view_w: Some(1220.0),
    }
}

#[test]
fn drill_back_escape_and_breadcrumbs_navigate_namespaces_and_proposals() {
    let mut s = tree();
    s.cam_x = 10.0;
    s.zoom = 2.0;
    s.selected = Some(kw("old"));
    let a = events::drill(&s, &kw("source"));
    let b = events::drill(&a, &kw("source.lua"));
    assert_eq!(vec!["source.lua", "source.lua.parser"], ids(&b));
    assert_eq!(vec![kw("source"), kw("lua")], b.focus);
    assert_eq!((0.0, 0.0, 2.0), (b.cam_x, b.cam_y, b.zoom));
    assert!(b.selected.is_none());
    assert_eq!(a.focus, events::escape(&b).focus);
    assert_eq!(a.focus, events::back(&b).focus);
    assert_eq!(s.focus, events::back(&s).focus);

    let crumbs = events::breadcrumbs(&b);
    assert_eq!(3, crumbs.len());
    assert_eq!("Tree", crumbs[0].name);
    assert_eq!(Some(kw("source")), crumbs[1].id);
    assert_eq!(Some(kw("source.lua")), crumbs[2].id);
    assert_eq!(
        a.focus,
        events::back_to(&b, Some(&kw("source"))).unwrap().focus
    );
    assert!(events::back_to(&b, None).unwrap().focus.is_empty());
    assert!(events::back_to(&b, Some(&kw("missing"))).is_none());
}

#[test]
fn source_tree_drill_ignores_same_named_nested_proposal_groups() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true :classes [{:id :client} {:id :client.packages} {:id :client.packages.inner} {:id :client.packages.inner.leaf}] :edges [] :proposals [{:id :split :name "Split" :layers [{:id :core :label "Core" :nses [{:id :client.packages :label "Packages" :nses [{:id :client.packages.inner :label "Inner" :nses [:client.packages.inner.leaf]}]}]}]}]}"#,
    )
    .unwrap();
    let s = document::new_state(
        doc,
        Some(Value::String("one".into())),
        None,
        None,
        &[],
        None,
    );
    let client = events::drill(&s, &kw("client"));
    let packages = events::drill(&client, &kw("client.packages"));
    assert_eq!(vec![kw("client"), kw("packages")], packages.focus);
    assert!(get(&packages.extra, "open-layer").is_none());
    let inner = events::drill(&packages, &kw("client.packages.inner"));
    assert_eq!(vec![kw("client"), kw("packages"), kw("inner")], inner.focus);
    assert_eq!(packages.focus, events::back(&inner).focus);

    let prop = events::show_proposal(&s, Some(&kw("split")));
    assert_eq!(Some(&kw("split")), get(&prop.extra, "proposal-id"));
    let opened = events::drill(&prop, &kw("proposal.core"));
    assert_eq!(Some(&kw("proposal.core")), get(&opened.extra, "open-layer"));
    let pcrumbs = events::breadcrumbs(&opened);
    assert_eq!(2, pcrumbs.len());
    assert_eq!(Some(kw("split")), pcrumbs[0].id);
    assert_eq!(Some(kw("proposal.core")), pcrumbs[1].id);
    assert!(get(&events::back(&opened).extra, "open-layer").is_none());
    assert!(get(&events::show_proposal(&prop, None).extra, "proposal-id").is_none());
}

#[test]
fn selection_detail_declutter_and_layer_id() {
    let s = tree();
    let c = scene::hit::class_by_id(&s.scene, &kw("source"))
        .unwrap()
        .clone();
    assert_eq!(
        Some(kw("source")),
        events::layer_id(Some(
            &parse("{:kind :class :id :source :drill? true}").unwrap()
        ))
    );
    assert!(events::layer_id(Some(&parse("{:kind :class :id :leaf}").unwrap())).is_none());
    assert_eq!(
        Some(kw("source")),
        events::layer_id(Some(
            &parse("{:kind :child :id :source.lua :parent :source}").unwrap()
        ))
    );

    let hit = parse("{:kind :class :id :source}").unwrap();
    let sel = events::select(&s, Some(&hit));
    assert_eq!(get(&c, "id"), get(sel.selected.as_ref().unwrap(), "id"));
    assert!(sel.detail_id.is_none());

    let opened = events::open_detail(&sel, Some(&hit));
    assert_eq!(Some(kw("source")), opened.detail_id);
    assert!(events::close_detail(&opened).detail_id.is_none());
    assert!(events::escape(&sel).selected.is_none());

    let tri = events::set_declutter(&s, &kw("triangles"));
    assert_eq!(Some(&kw("triangles")), get(&tri.extra, "declutter"));
    assert_eq!(tri.extra, events::set_declutter(&tri, &kw("unknown")).extra);
    let cycled = events::cycle_declutter(&s);
    assert_ne!(get(&s.extra, "declutter"), get(&cycled.extra, "declutter"));
}

#[test]
fn search_locate_and_fit_centre_in_world_coordinates() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true :classes [{:id :alpha.deep.parser :name "解析器" :ns "love.alpha.deep.parser"} {:id :beta.parser :name "解析器" :ns "love.beta.parser"}] :edges [{:from :alpha.deep.parser :to :beta.parser :kind :dependency}]}"#,
    )
    .unwrap();
    assert_eq!(2, scene::search::search(&doc, "解析").len());
    assert_eq!(1, scene::search::search(&doc, "LOVE.ALPHA.DEEP").len());
    assert_eq!(0, scene::search::search(&doc, "   ").len());

    let s = document::new_state(
        doc,
        Some(Value::String("one".into())),
        None,
        None,
        &[],
        None,
    );
    let a = events::locate(
        &s,
        &kw("alpha.deep.parser"),
        &Dims {
            window_w: 0.0,
            window_h: 600.0,
            view_w: Some(800.0),
        },
    );
    assert_eq!(vec![kw("alpha"), kw("deep")], a.focus);
    assert_eq!(Some(kw("alpha.deep.parser")), a.detail_id);
    let c = scene::hit::class_by_id(&a.scene, &kw("alpha.deep.parser")).unwrap();
    let r = scene::Rect::from_value(get(c, "rect").unwrap()).unwrap();
    assert_eq!(r.cx(), a.cam_x + 400.0 / a.zoom);
    assert_eq!(r.cy(), a.cam_y + 300.0 / a.zoom);
    assert_eq!(a.scene, events::locate(&a, &kw("gone"), &dims()).scene);

    let f = ViewState {
        scene: parse(
            r#"{:classes [{:id :a :rect {:x 0 :y 0 :w 2440 :h 1800}}] :packages [] :edges []}"#,
        )
        .unwrap(),
        ..Default::default()
    };
    let fitted = events::fit(&f, &dims());
    let expected_zoom = ((1220.0 - 2.0 * events::FIT_PADDING_PX) / 2440.0)
        .min((900.0 - 2.0 * events::FIT_PADDING_PX) / 1800.0);
    assert!((fitted.zoom - expected_zoom).abs() < 1e-12);
    assert!(fitted.zoom < events::MIN_READABLE_ZOOM);
    let top = fitted.cam_y;
    let bottom = fitted.cam_y + 900.0 / fitted.zoom;
    assert!((top + bottom - 1800.0).abs() <= 1e-6);
}

#[test]
fn initial_camera_enforces_readable_zoom_anchors_and_clamps() {
    let wide_scene = parse(
        r#"{:classes [
              {:id :iso   :rect {:x 100  :y 100 :w 200 :h 120}}
              {:id :entry :rect {:x 600  :y 120 :w 200 :h 120}}
              {:id :mid   :rect {:x 1400 :y 140 :w 200 :h 120}}
              {:id :leaf  :rect {:x 2400 :y 160 :w 200 :h 120}}
            ]
            :packages []
            :edges [
              {:from :entry :to :mid}
              {:from :entry :to :leaf}
              {:from :mid   :to :leaf}
            ]}"#,
    )
    .unwrap();
    let narrow = Dims {
        window_w: 640.0,
        window_h: 800.0,
        view_w: None,
    };
    let mut s = ViewState {
        scene: wide_scene,
        fit_pending: true,
        ..ViewState::default()
    };

    // Explicit fit shows the whole wide diagram without the 0.75 floor.
    let fitted = events::fit(&s, &narrow);
    assert!(fitted.zoom < events::MIN_READABLE_ZOOM);
    assert!(!fitted.fit_pending);

    // Initial camera enforces zoom >= 0.75 (class name >= 12 CSS px) and anchors on root :entry
    // (zero in-degree with highest out-degree = 2, beating isolated :iso with out-degree = 0).
    let init = events::initial_camera(&s, &narrow);
    assert!((init.zoom - events::MIN_READABLE_ZOOM).abs() < 1e-12);
    assert!(init.zoom * events::CANVAS_FONT_PX >= events::MIN_READABLE_NAME_PX);
    assert!(!init.fit_pending);
    let vis_w = narrow.window_w / init.zoom;
    let pad_w = events::FIT_PADDING_PX / init.zoom;
    let entry_cx = 700.0;
    assert!(
        ((init.cam_x + vis_w / 2.0) - entry_cx).abs() < 1e-6,
        "expected root :entry cx={entry_cx}, got {}",
        init.cam_x + vis_w / 2.0
    );

    // Selected class takes priority over root entry node.
    s.selected = Some(parse("{:kind :class :id :mid}").unwrap());
    let sel_init = events::initial_camera(&s, &narrow);
    assert!((sel_init.zoom - events::MIN_READABLE_ZOOM).abs() < 1e-12);
    assert!(((sel_init.cam_x + vis_w / 2.0) - 1500.0).abs() < 1e-6);

    // Selecting far-right class clamps camera to scene right bound + 16 CSS px padding.
    s.selected = Some(parse("{:kind :class :id :leaf}").unwrap());
    let right_init = events::initial_camera(&s, &narrow);
    let right_edge_screen = (2600.0 - right_init.cam_x) * right_init.zoom;
    assert!(
        (right_edge_screen - (narrow.window_w - events::FIT_PADDING_PX)).abs() < 1e-6,
        "right edge screen={right_edge_screen}"
    );
    assert!(right_init.cam_x >= 100.0 - pad_w);

    // Pure cycle (no zero in-degree node) falls back to leftmost-topmost class, clamped to left pad.
    let cycle = ViewState {
        scene: parse(
            r#"{:classes [
                  {:id :b :rect {:x 1400 :y 100 :w 200 :h 120}}
                  {:id :a :rect {:x 100  :y 100 :w 200 :h 120}}
                  {:id :c :rect {:x 2400 :y 100 :w 200 :h 120}}
                ]
                :packages []
                :edges [{:from :a :to :b} {:from :b :to :c} {:from :c :to :a}]}"#,
        )
        .unwrap(),
        fit_pending: true,
        ..ViewState::default()
    };
    let cycle_init = events::initial_camera(&cycle, &narrow);
    let left_edge_screen = (100.0 - cycle_init.cam_x) * cycle_init.zoom;
    assert!(
        (left_edge_screen - events::FIT_PADDING_PX).abs() < 1e-6,
        "left edge screen={left_edge_screen}"
    );

    // settle() applies initial_camera when fit_pending is true, and preserves camera when false.
    let settled = events::settle(&cycle, &narrow);
    assert_eq!(settled.zoom, cycle_init.zoom);
    assert_eq!(settled.cam_x, cycle_init.cam_x);
    let mut restored = settled.clone();
    restored.cam_x = 42.0;
    restored.cam_y = 84.0;
    restored.zoom = 0.5;
    let kept = events::settle(&restored, &narrow);
    assert_eq!((42.0, 84.0, 0.5), (kept.cam_x, kept.cam_y, kept.zoom));

    // Cycle plus a far-right isolated node (out_degree == 0) must not anchor on the isolated node;
    // it falls back to leftmost-topmost (:hub) instead.
    let cycle_with_iso = ViewState {
        scene: parse(
            r#"{:classes [
                  {:id :hub :rect {:x 100  :y 100 :w 200 :h 120}}
                  {:id :dep :rect {:x 500  :y 100 :w 200 :h 120}}
                  {:id :iso :rect {:x 1600 :y 100 :w 200 :h 120}}
                ]
                :packages []
                :edges [{:from :hub :to :dep} {:from :dep :to :hub}]}"#,
        )
        .unwrap(),
        fit_pending: true,
        ..ViewState::default()
    };
    let cycle_iso_init = events::initial_camera(&cycle_with_iso, &narrow);
    let hub_left_screen = (100.0 - cycle_iso_init.cam_x) * cycle_iso_init.zoom;
    assert!(
        (hub_left_screen - events::FIT_PADDING_PX).abs() < 1e-6,
        "expected leftmost :hub at left padding, got screen x={hub_left_screen}"
    );

    // Oversized anchor class (taller than viewport at zoom) keeps its top header on-screen at +16 CSS px.
    let tall = ViewState {
        scene: parse(
            r#"{:classes [
                  {:id :tall :rect {:x 100 :y 100 :w 200 :h 1400}}
                  {:id :side :rect {:x 500 :y 100 :w 200 :h 120}}
                ]
                :packages []
                :edges [{:from :tall :to :side}]}"#,
        )
        .unwrap(),
        fit_pending: true,
        ..ViewState::default()
    };
    let tall_init = events::initial_camera(&tall, &narrow);
    let tall_top_screen = (100.0 - tall_init.cam_y) * tall_init.zoom;
    assert!(
        (tall_top_screen - events::FIT_PADDING_PX).abs() < 1e-6,
        "expected oversized anchor top at +16 CSS px, got screen y={tall_top_screen}"
    );
}
