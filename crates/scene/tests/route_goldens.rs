use crate::common;

use common::{assert_close, assert_golden_tolerance, items, read_edn};
use edn::record::get;
use edn::{Value, parse};
use scene::Rect;
use scene::events::{self, Dims};

const SCENARIOS: [&str; 8] = [
    "direct",
    "obstacle",
    "tie",
    "rank-hop",
    "attachments",
    "curve-lr",
    "route148",
    "proposal",
];

fn extra(scenario: &str) -> Value {
    match scenario {
        "proposal" => parse("{:proposal true}").unwrap(),
        _ => Value::Map(vec![]),
    }
}

fn document(scenario: &str) -> Value {
    let text = std::fs::read_to_string(common::fixture(
        "route-goldens",
        &format!("{scenario}.ir.edn"),
    ))
    .unwrap();
    scene::ir::read_document(&text).unwrap()
}

fn compiled(scenario: &str) -> Value {
    scene::document::compile_view(&document(scenario), &[], &[], &extra(scenario))
}

fn curves(scenario: &str, scene: &Value) -> Vec<Value> {
    let projection = scene::cli::project(
        &document(scenario),
        None,
        &Value::Vector(vec![]),
        &extra(scenario),
    );
    let edges = items(get(scene, "edges"));
    if get(&projection, "sections").is_none() {
        let projected = items(get(&projection, "edges"));
        assert_eq!(edges.len(), projected.len(), "{scenario}: projected edges");
        return projected
            .iter()
            .map(|p| get(p, "curve").cloned().expect("projected :curve"))
            .collect();
    }
    let rect_of = |id: Option<&Value>| {
        items(get(scene, "classes"))
            .iter()
            .find(|c| get(c, "id") == id)
            .and_then(|c| get(c, "rect"))
            .and_then(Rect::from_value)
    };
    edges
        .iter()
        .map(|e| {
            scene::cli::edge_curve(
                &items(get(e, "points")),
                rect_of(get(e, "from")),
                rect_of(get(e, "to")),
            )
        })
        .collect()
}

#[test]
fn all_route_goldens_match_and_are_deterministic() {
    for scenario in SCENARIOS {
        let scene = compiled(scenario);
        let want = read_edn(&common::fixture(
            "route-goldens",
            &format!("{scenario}.geometry.edn"),
        ));
        assert_golden_tolerance(&want, scenario);
        assert_close(
            get(&want, "size").unwrap(),
            get(&scene, "size"),
            &format!("{scenario} size"),
        );
        let (want_classes, got_classes) =
            (items(get(&want, "classes")), items(get(&scene, "classes")));
        assert_eq!(want_classes.len(), got_classes.len(), "{scenario}: classes");
        for (i, (w, g)) in want_classes.iter().zip(&got_classes).enumerate() {
            assert_eq!(get(w, "id"), get(g, "id"), "{scenario}: class[{i}] id");
            assert_close(
                get(w, "rect").unwrap(),
                get(g, "rect"),
                &format!("{scenario} class[{i}] rect"),
            );
        }
        let (want_edges, got_edges) = (items(get(&want, "edges")), items(get(&scene, "edges")));
        let edge_curves = curves(scenario, &scene);
        assert_eq!(want_edges.len(), got_edges.len(), "{scenario}: edges");
        for (i, (w, g)) in want_edges.iter().zip(&got_edges).enumerate() {
            let at = format!("{scenario} edge[{i}]");
            for k in [
                "from",
                "to",
                "kind",
                "head",
                "points",
                "tip",
                "behind",
                "draw-bounds",
                "strokes",
            ] {
                assert_close(get(w, k).unwrap(), get(g, k), &format!("{at} {k}"));
            }
            assert_close(
                get(w, "curve").unwrap(),
                Some(&edge_curves[i]),
                &format!("{at} curve"),
            );
        }
        assert_eq!(scene, compiled(scenario), "{scenario}: deterministic");
    }
}

#[test]
fn fit_and_window_size_leave_world_routes_unchanged() {
    let jvm = common::fixture("jvm-goldens", "rust.ir.edn");
    let doc = scene::ir::read_document(&std::fs::read_to_string(jvm).unwrap()).unwrap();
    let start = scene::document::new_state(doc.clone(), None, None, None, &[], None);
    let routes = get(&start.scene, "edges").cloned();
    let mut s = start.clone();
    for (w, h) in [(1500.0, 920.0), (640.0, 480.0), (3840.0, 2160.0)] {
        s = events::fit(
            &s,
            &Dims {
                window_w: w,
                window_h: h,
                view_w: None,
            },
        );
        assert_eq!(routes, get(&s.scene, "edges").cloned());
    }
    assert_eq!(
        routes,
        get(
            &scene::document::compile_view(&doc, &[], &[], &Value::Map(vec![])),
            "edges"
        )
        .cloned()
    );
}
