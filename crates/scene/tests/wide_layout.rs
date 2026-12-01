use crate::common;

use edn::Value;
use edn::record::{flag, get, local_name, num, seq};
use scene::document::ViewState;
use scene::{Dims, Rect, vec2};
use std::collections::{BTreeSet, HashMap};

fn rect(v: &Value) -> Option<Rect> {
    get(v, "rect").and_then(Rect::from_value)
}

fn key(v: &Value) -> String {
    edn::encode(v).unwrap()
}

#[test]
fn wide_layout_invariants_hold_across_self_hosted_views() {
    let dims = Dims {
        window_w: 1500.0,
        window_h: 920.0,
        view_w: Some(1220.0),
    };
    let fit_zoom = |scene: &Value| {
        scene::events::fit(
            &ViewState {
                scene: scene.clone(),
                ..ViewState::default()
            },
            &dims,
        )
        .zoom
    };
    let default = common::self_hosted_views();
    let wide = common::self_hosted_views_with(&common::wide());
    let again = common::self_hosted_views_with(&common::wide());

    for (((focus, d), (_, w)), (_, w2)) in default.iter().zip(&wide).zip(&again) {
        assert_eq!(w, w2, "{focus:?} deterministic");
        if ![":edn", ":main"].contains(focus) {
            let (zd, zw) = (fit_zoom(d), fit_zoom(w));
            assert!(zw >= 0.4 && zw >= zd, "{focus:?}: wide {zw:.3} vs {zd:.3}");
        }

        // No wide relationship crosses an unrelated class box or oval.
        let classes: Vec<(&Value, Rect)> = seq(get(w, "classes"))
            .iter()
            .filter(|c| !flag(c, "dummy?"))
            .filter_map(|c| Some((get(c, "id")?, rect(c)?)))
            .collect();
        for e in seq(get(w, "edges")) {
            let ps: Vec<[f64; 2]> = seq(get(e, "points")).iter().filter_map(vec2).collect();
            let ends = [get(e, "from"), get(e, "to")];
            for (id, r) in &classes {
                if ends.contains(&Some(*id)) {
                    continue;
                }
                let crosses = ps.windows(2).any(|seg| {
                    let (p, q) = (seg[0], seg[1]);
                    p[0].min(q[0]) < r.right()
                        && p[0].max(q[0]) > r.x
                        && p[1].min(q[1]) < r.bottom()
                        && p[1].max(q[1]) > r.y
                });
                assert!(!crosses, "{focus:?}: {ends:?} crosses {id:?}");
            }
        }

        // Levels, violations, and rank order match the default layout.
        let levels = |s: &Value| -> HashMap<String, Option<f64>> {
            seq(get(s, "classes"))
                .iter()
                .map(|c| (key(get(c, "id").unwrap()), get(c, "level").and_then(num)))
                .collect()
        };
        let violations = |s: &Value| -> HashMap<String, bool> {
            seq(get(s, "edges"))
                .iter()
                .map(|e| {
                    (
                        format!("{:?}->{:?}", get(e, "from"), get(e, "to")),
                        flag(e, "violating"),
                    )
                })
                .collect()
        };
        assert_eq!(levels(d), levels(w), "{focus:?} levels");
        assert_eq!(violations(d), violations(w), "{focus:?} violations");

        let ranks = |s: &Value| -> HashMap<String, f64> {
            seq(get(s, "classes"))
                .iter()
                .filter(|c| !flag(c, "dummy?"))
                .filter_map(|c| Some((key(get(c, "id")?), get(c, "rank").and_then(num)?)))
                .collect()
        };
        let (rd, rw) = (ranks(d), ranks(w));
        assert_eq!(rd.keys().collect::<BTreeSet<_>>(), rw.keys().collect());
        for (a, ra) in &rd {
            for (b, rb) in &rd {
                if ra > rb {
                    assert!(rw[a] > rw[b], "{focus:?} {a} before {b}");
                }
            }
        }
    }

    // Indicators stay above/below their box under wide + triangles declutter.
    let mut extra = common::wide();
    extra.assoc(Value::keyword("declutter"), Value::keyword("triangles"));
    let mut drawn = 0;
    for (focus, scene) in common::self_hosted_views_with(&extra) {
        let rects: HashMap<String, Rect> = seq(get(&scene, "classes"))
            .iter()
            .filter_map(|c| Some((key(get(c, "id")?), rect(c)?)))
            .collect();
        for ind in seq(get(&scene, "dep-indicators")) {
            drawn += 1;
            let r = rects[&key(get(ind, "id").unwrap())];
            let ys: Vec<f64> = seq(get(ind, "triangle"))
                .iter()
                .filter_map(vec2)
                .map(|p| p[1])
                .collect();
            match get(ind, "dir").and_then(local_name) {
                Some("in") => assert!(ys.iter().all(|y| *y <= r.y), "{focus:?} {ind:?}"),
                _ => assert!(ys.iter().all(|y| *y >= r.bottom()), "{focus:?} {ind:?}"),
            }
        }
    }
    assert!(drawn > 0);
}
