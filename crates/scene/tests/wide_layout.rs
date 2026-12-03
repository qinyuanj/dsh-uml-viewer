use crate::common;

use edn::record::{flag, get, local_name, num, seq};
use edn::{Value, parse};
use scene::{Rect, vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn rect(v: &Value) -> Option<Rect> {
    get(v, "rect").and_then(Rect::from_value)
}

fn key(v: &Value) -> String {
    edn::encode(v).unwrap()
}

/// Group non-dummy, non-foreign leveled classes by integer level,
/// returning `(level, y_min, y_max, member_ids)` sorted descending by level.
fn level_bands(scene: &Value) -> Vec<(i64, f64, f64, BTreeSet<String>)> {
    let mut by_level: BTreeMap<i64, (f64, f64, BTreeSet<String>)> = BTreeMap::new();
    for c in seq(get(scene, "classes")) {
        if flag(c, "dummy?") || flag(c, "foreign") {
            continue;
        }
        let Some(id) = get(c, "id") else {
            continue;
        };
        let id_key = key(id);
        let Some(lv) = get(c, "level").and_then(num) else {
            continue;
        };
        let Some(r) = rect(c) else {
            continue;
        };
        let entry = by_level
            .entry(lv as i64)
            .or_insert_with(|| (f64::INFINITY, f64::NEG_INFINITY, BTreeSet::new()));
        entry.0 = entry.0.min(r.y);
        entry.1 = entry.1.max(r.bottom());
        entry.2.insert(id_key);
    }
    by_level
        .into_iter()
        .rev()
        .map(|(lv, (y0, y1, ids))| (lv, y0, y1, ids))
        .collect()
}

/// Membership signature of each level band sorted descending by level.
fn band_membership(scene: &Value) -> Vec<(i64, BTreeSet<String>)> {
    level_bands(scene)
        .into_iter()
        .map(|(lv, _, _, ids)| (lv, ids))
        .collect()
}

fn assert_directed_vertical_edges(scene: &Value, context: &str) {
    for e in seq(get(scene, "edges")) {
        let ps: Vec<[f64; 2]> = seq(get(e, "points")).iter().filter_map(vec2).collect();
        let (first_y, last_y) = (ps.first().unwrap()[1], ps.last().unwrap()[1]);
        if flag(e, "violating") {
            assert!(
                first_y > last_y,
                "{context}: violating routed edge must travel upward"
            );
        } else {
            assert!(
                first_y < last_y,
                "{context}: normal routed edge must travel downward"
            );
        }
    }
}

fn assert_descending_disjoint_bands(scene: &Value, context: &str) {
    let bands = level_bands(scene);
    for pair in bands.windows(2) {
        let (hi_lv, _, hi_bottom, _) = &pair[0];
        let (lo_lv, lo_top, _, _) = &pair[1];
        assert!(
            *hi_bottom < *lo_top,
            "{context}: level {hi_lv} bottom ({hi_bottom:.1}) should sit strictly above level {lo_lv} top ({lo_top:.1})"
        );
    }
}

#[test]
fn architecture_layer_layout_invariants_hold_across_self_hosted_views() {
    let default = common::self_hosted_views();
    let wide = common::self_hosted_views_with(&common::wide());
    let again = common::self_hosted_views_with(&common::wide());
    let mut extra_narrow = common::wide();
    extra_narrow.assoc(Value::keyword("aspect"), Value::Float(0.4));
    let wide_narrow = common::self_hosted_views_with(&extra_narrow);
    let mut extra_broad = common::wide();
    extra_broad.assoc(Value::keyword("aspect"), Value::Float(4.0));
    let wide_broad = common::self_hosted_views_with(&extra_broad);

    for (((((focus, d), (_, w)), (_, w2)), (_, wn)), (_, wb)) in default
        .iter()
        .zip(&wide)
        .zip(&again)
        .zip(&wide_narrow)
        .zip(&wide_broad)
    {
        assert_eq!(w, w2, "{focus:?} deterministic");

        // Replaced the pre-#183 `zw >= 0.4 && zw >= zd` fit-zoom check: views
        // with architectural levels now stay vertical top-to-bottom rather than
        // rotating LR or folding bands to maximize canvas fit zoom (#183).
        assert_descending_disjoint_bands(d, &format!("{focus:?} default"));
        assert_descending_disjoint_bands(w, &format!("{focus:?} wide"));
        assert_descending_disjoint_bands(wn, &format!("{focus:?} wide aspect 0.4"));
        assert_descending_disjoint_bands(wb, &format!("{focus:?} wide aspect 4.0"));

        for (tag, scene) in [
            ("default", d),
            ("wide", w),
            ("wide aspect 0.4", wn),
            ("wide aspect 4.0", wb),
        ] {
            if let Some((_, _, lowest_bottom, _)) = level_bands(scene).last() {
                for c in seq(get(scene, "classes")) {
                    if flag(c, "foreign")
                        && let Some(r) = rect(c)
                    {
                        assert!(
                            *lowest_bottom < r.y,
                            "{focus:?} {tag}: foreign oval {:?} (y={:.1}) should sit below innermost layer bottom ({lowest_bottom:.1})",
                            get(c, "id"),
                            r.y
                        );
                    }
                }
            }
        }
        assert_eq!(
            band_membership(d),
            band_membership(w),
            "{focus:?} default vs wide band membership & order"
        );
        assert_eq!(
            band_membership(wn),
            band_membership(wb),
            "{focus:?} aspect ratio does not alter band membership & order"
        );

        // No wide relationship crosses an unrelated class box or oval.
        assert_no_edge_crosses_unrelated_boxes(w, &format!("{focus:?}"));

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

fn rect_of(scene: &Value, id: &str) -> Rect {
    let want = parse(id).unwrap();
    seq(get(scene, "classes"))
        .iter()
        .find(|c| get(c, "id") == Some(&want))
        .and_then(rect)
        .unwrap_or_else(|| panic!("missing rect for {id}"))
}

fn assert_same_horizontal_band(a: Rect, b: Rect, context: &str) {
    assert!(
        a.y < b.bottom() && b.y < a.bottom(),
        "{context}: expected horizontal band overlap, got a={a:?} vs b={b:?}"
    );
    assert!(
        a.right() <= b.x || b.right() <= a.x,
        "{context}: expected side-by-side non-overlapping boxes, got a={a:?} vs b={b:?}"
    );
}

#[test]
fn leveled_source_view_keeps_same_level_bands_spacing_and_dep_directions() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "Layered"
            :levels [[core util] [api worker repo gateway] [app]]
            :classes [{:id :app :name "app" :level 2}
                      {:id :api :name "api" :level 1}
                      {:id :worker :name "worker" :level 1}
                      {:id :repo :name "repo" :level 1}
                      {:id :gateway :name "gateway" :level 1}
                      {:id :core :name "core" :level 0}
                      {:id :util :name "util" :level 0}]
            :edges [{:from :app :to :api :kind :dependency}
                    {:from :app :to :worker :kind :dependency}
                    {:from :worker :to :repo :kind :dependency}
                    {:from :api :to :core :kind :dependency}
                    {:from :repo :to :core :kind :dependency}
                    {:from :gateway :to :util :kind :dependency}
                    {:from :app :to :gateway :kind :dependency}
                    {:from :core :to :app :kind :dependency :violating true}]}"#,
    )
    .unwrap();

    let extras = [
        ("default", "{}"),
        ("wide", "{:wide true}"),
        ("wide-narrow", "{:wide true :aspect 0.3}"),
        ("wide-broad", "{:wide true :aspect 4.0}"),
    ];
    let mut baseline_bands: Option<Vec<(i64, BTreeSet<String>)>> = None;
    for (label, extra_edn) in extras {
        let scene = scene::document::compile_view(&doc, &[], &[], &parse(extra_edn).unwrap());
        assert_descending_disjoint_bands(&scene, label);
        let membership = band_membership(&scene);
        if let Some(first) = &baseline_bands {
            assert_eq!(first, &membership, "{label}: identical band membership");
        } else {
            baseline_bands = Some(membership);
        }

        let app = rect_of(&scene, ":app");
        let api = rect_of(&scene, ":api");
        let worker = rect_of(&scene, ":worker");
        let repo = rect_of(&scene, ":repo");
        let gateway = rect_of(&scene, ":gateway");
        let core = rect_of(&scene, ":core");
        let util = rect_of(&scene, ":util");

        if label == "wide-narrow" {
            // `:aspect 0.3` shrinks available canvas width below `[api, repo, gateway]` (440px) and
            // `[core, util]` (280px), so #185 wraps those wide bands within their own levels without
            // moving any component across levels or inverting level order.
            assert_no_edge_crosses_unrelated_boxes(&scene, label);
            let l1_rows = horizontal_rows(&[api, worker, repo, gateway]);
            let l0_rows = horizontal_rows(&[core, util]);
            assert!(
                l1_rows.len() > 2 && l0_rows.len() > 1,
                "{label}: narrow aspect wraps overflowing peer bands inside levels (l1={}, l0={})",
                l1_rows.len(),
                l0_rows.len()
            );
            assert!(
                worker.bottom() < repo.y,
                "{label}: intra-level worker->repo order stays downward"
            );
            let l1_top = l1_rows[0].iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
            let l1_bottom = l1_rows
                .last()
                .unwrap()
                .iter()
                .map(|r| r.bottom())
                .fold(0.0, f64::max);
            let l0_top = l0_rows[0].iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
            let top_level_gap = l1_top - app.bottom();
            let bottom_level_gap = l0_top - l1_bottom;
            for pair in l1_rows.windows(2).chain(l0_rows.windows(2)) {
                let inner_gap = pair[1].iter().map(|r| r.y).fold(f64::INFINITY, f64::min)
                    - pair[0].iter().map(|r| r.bottom()).fold(0.0, f64::max);
                assert!(
                    inner_gap > 0.0,
                    "{label}: wrapped intra-band rows stay vertically separated ({inner_gap:.1})"
                );
                assert!(
                    top_level_gap > inner_gap && bottom_level_gap > inner_gap,
                    "{label}: inter-level gaps ({top_level_gap:.1}, {bottom_level_gap:.1}) > wrap gap ({inner_gap:.1})"
                );
            }
        } else {
            // Same-level peer components without intra-level order share one horizontal band when width suffices.
            assert_same_horizontal_band(api, repo, &format!("{label}: level 1 api vs repo"));
            assert_same_horizontal_band(
                repo,
                gateway,
                &format!("{label}: level 1 repo vs gateway"),
            );
            assert_same_horizontal_band(core, util, &format!("{label}: level 0 core vs util"));

            // Intra-level dependency places worker above repo cleanly, with level gap > subrow gap.
            let subrow_gap = repo.y - worker.bottom();
            let top_level_gap = worker.y - app.bottom();
            let bottom_level_gap =
                core.y.min(util.y) - api.bottom().max(repo.bottom()).max(gateway.bottom());
            assert!(
                subrow_gap > 0.0,
                "{label}: intra-level worker->repo subrow gap should be positive ({subrow_gap:.1})"
            );
            assert!(
                top_level_gap > subrow_gap && bottom_level_gap > subrow_gap,
                "{label}: inter-level gaps ({top_level_gap:.1}, {bottom_level_gap:.1}) must exceed subrow gap ({subrow_gap:.1})"
            );
        }

        // Normal dependencies flow top-to-bottom; violating dependency flows bottom-to-top.
        assert!(
            app.cy() < api.cy() && api.cy() < core.cy(),
            "{label}: normal deps point down"
        );
        assert!(
            core.cy() > app.cy(),
            "{label}: violating dep core->app points up"
        );
        assert_directed_vertical_edges(&scene, label);
    }

    // Non-hierarchical diagrams supplied with :direction :lr also honor levels TB.
    let lr_leveled = scene::ir::read_document(
        r#"{:direction :lr
            :packages [{:id :view :label "View"
                        :classes [{:id :app :name "app" :level 1}
                                  {:id :core :name "core" :level 0}]}]
            :edges [{:from :app :to :core :kind :dependency}]}"#,
    )
    .unwrap();
    let scene = scene::document::compile_view(&lr_leveled, &[], &[], &Value::Map(vec![]));
    let app = rect_of(&scene, ":d0-app");
    let core = rect_of(&scene, ":d0-core");
    assert!(
        app.bottom() < core.y,
        "explicit LR diagram with :level still renders TB (app={app:?}, core={core:?})"
    );
}

#[test]
fn proposal_view_honors_layer_bands_without_wide_folding() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "App"
            :classes [{:id :domain.model :name "Model"}
                      {:id :app.service :name "Service"}
                      {:id :app.handler :name "Handler"}
                      {:id :app.worker :name "Worker"}
                      {:id :edge.http :name "Http"}
                      {:id :edge.cli :name "Cli"}]
            :edges [{:from :edge.http :to :app.handler :kind :dependency}
                    {:from :edge.cli :to :app.service :kind :dependency}
                    {:from :app.handler :to :app.service :kind :dependency}
                    {:from :app.service :to :domain.model :kind :dependency}
                    {:from :app.worker :to :domain.model :kind :dependency}
                    {:from :domain.model :to :edge.http :kind :dependency}]
            :proposals [{:id :clean
                         :name "Clean Layers"
                         :layers [{:id :core :label "Core" :nses [:domain.model]}
                                  {:id :usecases :label "UseCases"
                                   :nses [{:id :flows :label "Flows" :nses [:app.handler :app.service]}
                                          :app.worker]}
                                  {:id :adapters :label "Adapters" :nses [:edge.http :edge.cli]}]}]}"#,
    )
    .unwrap();

    let variants = [
        ("default", "{:proposal true}"),
        ("wide", "{:proposal true :wide true}"),
        ("wide-narrow", "{:proposal true :wide true :aspect 0.3}"),
        ("wide-broad", "{:proposal true :wide true :aspect 4.0}"),
    ];

    let mut baseline_bands: Option<Vec<(i64, BTreeSet<String>)>> = None;
    for (label, extra_edn) in variants {
        let scene = scene::document::compile_view(&doc, &[], &[], &parse(extra_edn).unwrap());
        assert_descending_disjoint_bands(&scene, label);

        let http = rect_of(&scene, ":edge.http");
        let cli = rect_of(&scene, ":edge.cli");
        let flows = rect_of(&scene, ":flows");
        let worker = rect_of(&scene, ":app.worker");
        let model = rect_of(&scene, ":domain.model");

        if label == "wide-narrow" {
            // `:aspect 0.3` (265.2px) is narrower than 2-box layers (280px), so #185 wraps inside each
            // layer while keeping Adapters (L2) > UseCases (L1) > Core (L0) cleanly disjoint.
            assert_no_edge_crosses_unrelated_boxes(&scene, label);
            assert!(
                horizontal_rows(&[http, cli]).len() > 1,
                "{label}: narrow aspect wraps Adapters band internally"
            );
            assert!(
                horizontal_rows(&[flows, worker]).len() > 1,
                "{label}: narrow aspect wraps UseCases band internally"
            );
        } else {
            // Same-layer components share a horizontal band when width suffices.
            assert_same_horizontal_band(http, cli, &format!("{label}: adapters band"));
            assert_same_horizontal_band(flows, worker, &format!("{label}: usecases band"));
        }

        // Outermost (Adapters, level 2) -> middle (UseCases, level 1) -> innermost (Core, level 0).
        assert!(
            http.bottom().max(cli.bottom()) < flows.y.min(worker.y),
            "{label}: L2 above L1"
        );
        assert!(
            flows.bottom().max(worker.bottom()) < model.y,
            "{label}: L1 above L0"
        );

        let membership = band_membership(&scene);
        assert_eq!(membership.len(), 3, "{label}: three distinct level bands");
        if let Some(first) = &baseline_bands {
            assert_eq!(
                first, &membership,
                "{label}: matches default band membership"
            );
        } else {
            baseline_bands = Some(membership);
        }

        // Normal dependencies point downward; violating dependency points upward.
        assert!(
            seq(get(&scene, "edges"))
                .iter()
                .any(|e| flag(e, "violating")),
            "{label}: proposal marks inward->outward dependency as violating"
        );
        assert_directed_vertical_edges(&scene, label);
    }

    // Open-layer views (both top-level layer and nested proposal group) also stay vertical TB.
    for extra_edn in [
        "{:proposal true :open-layer :proposal.adapters :wide true}",
        "{:proposal true :open-layer :flows :wide true}",
    ] {
        let scene = scene::document::compile_view(&doc, &[], &[], &parse(extra_edn).unwrap());
        assert_eq!(
            get(get(&scene, "diagram").unwrap(), "direction").and_then(local_name),
            Some("tb"),
            "{extra_edn}: layer view stays vertical TB"
        );
    }
    let adapters_open = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :open-layer :proposal.adapters :wide true}").unwrap(),
    );
    assert_same_horizontal_band(
        rect_of(&adapters_open, ":edge.http"),
        rect_of(&adapters_open, ":edge.cli"),
        "open-layer adapters wide",
    );
    let flows_open = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :open-layer :flows :wide true}").unwrap(),
    );
    assert!(
        rect_of(&flows_open, ":app.handler").bottom() < rect_of(&flows_open, ":app.service").y,
        "open-layer nested group keeps intra-layer dependency top-to-bottom"
    );

    // Collapsing classes (`:declutter :classes`) under wide also keeps layer packages descending TB.
    let collapsed = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :wide true :declutter :classes}").unwrap(),
    );
    let p_adapters = package_rect_of(&collapsed, ":proposal.adapters");
    let p_usecases = package_rect_of(&collapsed, ":proposal.usecases");
    let p_core = package_rect_of(&collapsed, ":proposal.core");
    assert!(
        p_adapters.bottom() < p_usecases.y && p_usecases.bottom() < p_core.y,
        "decluttered proposal packages stack outermost->innermost: {p_adapters:?}, {p_usecases:?}, {p_core:?}"
    );
}

#[test]
fn unleveled_wide_view_still_rotates_lr_and_folds() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "Chain"
            :classes [{:id :n0 :name "StepZeroWideComponentName"}
                      {:id :n1 :name "StepOneWideComponentName"}
                      {:id :n2 :name "StepTwoWideComponentName"}
                      {:id :n3 :name "StepThreeWideComponentName"}
                      {:id :n4 :name "StepFourWideComponentName"}
                      {:id :n5 :name "StepFiveWideComponentName"}
                      {:id :n6 :name "StepSixWideComponentName"}
                      {:id :n7 :name "StepSevenWideComponentName"}]
            :edges [{:from :n0 :to :n1 :kind :dependency}
                    {:from :n1 :to :n2 :kind :dependency}
                    {:from :n2 :to :n3 :kind :dependency}
                    {:from :n3 :to :n4 :kind :dependency}
                    {:from :n4 :to :n5 :kind :dependency}
                    {:from :n5 :to :n6 :kind :dependency}
                    {:from :n6 :to :n7 :kind :dependency}]}"#,
    )
    .unwrap();

    let default = scene::document::compile_view(&doc, &[], &[], &Value::Map(vec![]));
    assert_eq!(
        get(get(&default, "diagram").unwrap(), "direction").and_then(local_name),
        Some("tb")
    );
    assert!(rect_of(&default, ":n0").bottom() < rect_of(&default, ":n7").y);

    // Wide unleveled view rotates LR; broad aspect keeps all ranks in one left-to-right row.
    let wide_flat =
        scene::document::compile_view(&doc, &[], &[], &parse("{:wide true :aspect 20.0}").unwrap());
    assert_eq!(
        get(get(&wide_flat, "diagram").unwrap(), "direction").and_then(local_name),
        Some("lr")
    );
    let flat_rects: Vec<Rect> = (0..8)
        .map(|i| rect_of(&wide_flat, &format!(":n{i}")))
        .collect();
    for pair in flat_rects.windows(2) {
        assert!(
            pair[0].right() < pair[1].x,
            "unleveled wide LR advances left-to-right"
        );
    }

    // Default/narrower aspect folds the wide LR chain across multiple vertical shelves.
    let wide_folded =
        scene::document::compile_view(&doc, &[], &[], &parse("{:wide true :aspect 1.0}").unwrap());
    assert_eq!(
        get(get(&wide_folded, "diagram").unwrap(), "direction").and_then(local_name),
        Some("lr")
    );
    let folded_rects: Vec<Rect> = (0..8)
        .map(|i| rect_of(&wide_folded, &format!(":n{i}")))
        .collect();
    let max_bottom = folded_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max);
    assert!(
        max_bottom > folded_rects[0].bottom() + 40.0,
        "unleveled wide still folds into multiple shelves (first={:?}, max_bottom={max_bottom:.1})",
        folded_rects[0]
    );
    assert!(
        folded_rects[0].right() < folded_rects[1].x,
        "within the first shelf, dependencies still flow left-to-right"
    );
}

#[test]
fn isolated_leveled_components_stay_at_end_of_their_layer_band() {
    let source_doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "WithIsolated"
            :levels [[base] [mid] [top]]
            :classes [{:id :orphan_ui :name "OrphanUi" :level 2}
                      {:id :app :name "App" :level 2}
                      {:id :orphan_mid_first :name "OrphanMidFirst" :level 1}
                      {:id :worker :name "Worker" :level 1}
                      {:id :repo :name "Repo" :level 1}
                      {:id :orphan_mid_last :name "OrphanMidLast" :level 1}
                      {:id :lonely_base :name "LonelyBase" :level 0}]
            :edges [{:from :app :to :worker :kind :dependency}
                    {:from :worker :to :repo :kind :dependency}]}"#,
    )
    .unwrap();

    for (label, extra_edn) in [
        ("default", "{}"),
        ("wide", "{:wide true}"),
        ("wide-narrow", "{:wide true :aspect 0.3}"),
        ("wide-broad", "{:wide true :aspect 4.0}"),
    ] {
        let scene =
            scene::document::compile_view(&source_doc, &[], &[], &parse(extra_edn).unwrap());
        assert_descending_disjoint_bands(&scene, label);

        let orphan_ui = rect_of(&scene, ":orphan_ui");
        let app = rect_of(&scene, ":app");
        let orphan_mid_first = rect_of(&scene, ":orphan_mid_first");
        let worker = rect_of(&scene, ":worker");
        let repo = rect_of(&scene, ":repo");
        let orphan_mid_last = rect_of(&scene, ":orphan_mid_last");
        let lonely_base = rect_of(&scene, ":lonely_base");

        assert!(
            worker.bottom() < repo.y,
            "{label}: intra-level worker above repo"
        );
        if label == "wide-narrow" {
            // `:aspect 0.3` (265.2px) wraps multi-box bands internally, preserving trailing order of isolated components.
            assert!(
                app.bottom() < orphan_ui.y,
                "{label}: wrapped level 2 keeps isolated :orphan_ui after connected :app"
            );
            assert!(
                app.bottom().max(orphan_ui.bottom()) < worker.y,
                "{label}: wrapped level 2 stays strictly above level 1"
            );
            assert!(
                repo.bottom() < orphan_mid_first.y && orphan_mid_first.bottom() < orphan_mid_last.y,
                "{label}: wrapped level 1 trailing subrows keep connected :repo before isolated nodes"
            );
        } else {
            // Isolated top-level node stays in level 2 band, placed after connected peer `:app`.
            assert_same_horizontal_band(
                app,
                orphan_ui,
                &format!("{label}: level 2 app vs orphan_ui"),
            );
            assert!(
                app.right() < orphan_ui.x,
                "{label}: isolated :orphan_ui should sit after connected :app (app={app:?}, orphan_ui={orphan_ui:?})"
            );

            // Isolated mid-level nodes sit in the trailing subrow of level 1 after connected `:repo`.
            assert_same_horizontal_band(
                repo,
                orphan_mid_first,
                &format!("{label}: level 1 repo vs orphan_mid_first"),
            );
            assert_same_horizontal_band(
                orphan_mid_first,
                orphan_mid_last,
                &format!("{label}: level 1 orphan_mid_first vs orphan_mid_last"),
            );
            assert!(
                repo.right() < orphan_mid_first.x && orphan_mid_first.right() < orphan_mid_last.x,
                "{label}: isolated mid-level nodes trail connected :repo in order"
            );
        }

        // Level populated solely by an isolated component still stays in its level 0 band.
        let level1_bottom = worker
            .bottom()
            .max(repo.bottom())
            .max(orphan_mid_first.bottom())
            .max(orphan_mid_last.bottom());
        assert!(
            level1_bottom < lonely_base.y,
            "{label}: level 0 lonely_base sits strictly below level 1 ({level1_bottom:.1} < {:.1})",
            lonely_base.y
        );
    }

    // Multi-package proposal views also treat cross-package edges as connected and place isolated
    // members at the trailing end of their own layer band.
    let proposal_doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "ProposalIsolated"
            :classes [{:id :domain.core :name "Core"}
                      {:id :edge.iso :name "IsoEdge"}
                      {:id :edge.api :name "Api"}
                      {:id :edge.store :name "Store"}]
            :edges [{:from :edge.api :to :domain.core :kind :dependency}
                    {:from :edge.store :to :domain.core :kind :dependency}]
            :proposals [{:id :clean
                         :name "Clean"
                         :layers [{:id :domain :label "Domain" :nses [:domain.core]}
                                  {:id :edge :label "Edge"
                                   :nses [:edge.iso :edge.api :edge.store]}]}]}"#,
    )
    .unwrap();

    for (label, extra_edn) in [
        ("proposal-default", "{:proposal true}"),
        ("proposal-wide", "{:proposal true :wide true}"),
    ] {
        let scene =
            scene::document::compile_view(&proposal_doc, &[], &[], &parse(extra_edn).unwrap());
        let api = rect_of(&scene, ":edge.api");
        let store = rect_of(&scene, ":edge.store");
        let iso = rect_of(&scene, ":edge.iso");
        let core = rect_of(&scene, ":domain.core");

        assert_same_horizontal_band(api, store, &format!("{label}: api vs store"));
        assert_same_horizontal_band(store, iso, &format!("{label}: store vs iso"));
        assert!(
            api.right() < iso.x && store.right() < iso.x,
            "{label}: isolated :edge.iso sits at trailing end of edge band (api={api:?}, store={store:?}, iso={iso:?})"
        );
        assert!(
            api.bottom().max(store.bottom()).max(iso.bottom()) < core.y,
            "{label}: edge band above domain"
        );
    }
}

fn foreign_ovals(scene: &Value) -> Vec<(String, Rect)> {
    seq(get(scene, "classes"))
        .iter()
        .filter(|c| flag(c, "foreign"))
        .filter_map(|c| Some((key(get(c, "id")?), rect(c)?)))
        .collect()
}

fn package_rect_of(scene: &Value, id: &str) -> Rect {
    let want = parse(id).unwrap();
    seq(get(scene, "packages"))
        .iter()
        .find(|p| get(p, "id") == Some(&want))
        .and_then(rect)
        .unwrap_or_else(|| panic!("missing package rect for {id}"))
}

#[test]
fn foreign_ovals_sit_in_own_bottom_band_without_widening_project_layers() {
    let baseline_doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "ForeignBaseline"
            :levels [[core] [api store] [app]]
            :classes [{:id :app :name "App" :level 2}
                      {:id :api :name "Api" :level 1}
                      {:id :store :name "Store" :level 1}
                      {:id :core :name "Core" :level 0}
                      {:id :ext_a :name "AlphaExternalGatewayPkg" :foreign true}]
            :edges [{:from :app :to :api :kind :dependency}
                    {:from :app :to :store :kind :dependency}
                    {:from :api :to :core :kind :dependency}
                    {:from :store :to :ext_a :kind :dependency}
                    {:from :core :to :ext_a :kind :dependency}]}"#,
    )
    .unwrap();

    let wide_foreign_doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "ForeignManyWide"
            :levels [[core] [api store] [app]]
            :classes [{:id :app :name "App" :level 2}
                      {:id :api :name "Api" :level 1}
                      {:id :store :name "Store" :level 1}
                      {:id :core :name "Core" :level 0}
                      {:id :ext_a :name "AlphaExternalGatewayPkg" :foreign true}
                      {:id :ext_b :name "BravoExternalRuntimePkg" :foreign true}
                      {:id :ext_c :name "CharlieExternalStoragePkg" :foreign true}
                      {:id :ext_d :name "DeltaExternalMetricsPkg" :foreign true}
                      {:id :ext_e :name "EchoExternalTelemetryPkg" :foreign true}]
            :edges [{:from :app :to :api :kind :dependency}
                    {:from :app :to :store :kind :dependency}
                    {:from :api :to :core :kind :dependency}
                    {:from :store :to :ext_a :kind :dependency}
                    {:from :core :to :ext_b :kind :dependency}
                    {:from :core :to :ext_c :kind :dependency}
                    {:from :core :to :ext_d :kind :dependency}
                    {:from :core :to :ext_e :kind :dependency}]}"#,
    )
    .unwrap();

    for (label, extra_edn) in [
        ("default", "{}"),
        ("wide", "{:wide true}"),
        ("wide-narrow", "{:wide true :aspect 0.25}"),
        ("wide-broad", "{:wide true :aspect 5.0}"),
    ] {
        let extra = parse(extra_edn).unwrap();
        let base_scene = scene::document::compile_view(&baseline_doc, &[], &[], &extra);
        let many_scene = scene::document::compile_view(&wide_foreign_doc, &[], &[], &extra);

        let base_pkg = package_rect_of(&base_scene, ":view");
        let many_pkg = package_rect_of(&many_scene, ":view");

        // Foreign ellipses do not inflate project layer band width allocation or package width.
        assert!(
            (many_pkg.w - base_pkg.w).abs() < 1e-6,
            "{label}: wide foreign band must not widen project package (base={}, many={})",
            base_pkg.w,
            many_pkg.w
        );
        let many_project_span = [":app", ":api", ":store", ":core"]
            .iter()
            .map(|id| rect_of(&many_scene, id))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(x0, x1), r| {
                (x0.min(r.x), x1.max(r.right()))
            });
        assert!(
            many_project_span.1 - many_project_span.0 < base_pkg.w,
            "{label}: project classes stay within project layer width ({:.1}..{:.1}, pkg.w={:.1})",
            many_project_span.0,
            many_project_span.1,
            many_pkg.w
        );

        // Foreign ellipses sit strictly below the innermost layer and share ONE horizontal band.
        let (_, _, lowest_project_bottom, _) = level_bands(&many_scene).pop().unwrap();
        let ovals = foreign_ovals(&many_scene);
        assert_eq!(ovals.len(), 5, "{label}: all 5 foreign ovals rendered");
        for (id, r) in &ovals {
            assert!(
                lowest_project_bottom < r.y && many_pkg.bottom() < r.y,
                "{label}: foreign oval {id} (y={:.1}) must sit below core ({lowest_project_bottom:.1}) and package ({:.1})",
                r.y,
                many_pkg.bottom()
            );
        }
        let mut by_x = ovals;
        by_x.sort_by(|a, b| a.1.x.partial_cmp(&b.1.x).unwrap());
        let foreign_band_w = by_x.last().unwrap().1.right() - by_x.first().unwrap().1.x;
        assert!(
            foreign_band_w > many_pkg.w,
            "{label}: test fixture exercises a foreign band ({foreign_band_w:.1}) wider than project layers ({:.1})",
            many_pkg.w
        );
        for pair in by_x.windows(2) {
            assert_same_horizontal_band(
                pair[0].1,
                pair[1].1,
                &format!("{label}: {} vs {}", pair[0].0, pair[1].0),
            );
        }
    }

    // Also verify non-hierarchical leveled diagrams with isolated foreign ovals place them in the
    // same horizontal band at the trailing end without inflating project package width.
    let raw_foreign_doc = scene::ir::read_document(
        r#"{:packages [{:id :view :label "View"
                        :classes [{:id :app :name "App" :level 1}
                                  {:id :core :name "Core" :level 0}]}]
            :foreign [{:id :ext_iso :name "IsolatedExternalPackage" :foreign true}
                      {:id :ext_used :name "ConnectedExternalPackage" :foreign true}]
            :edges [{:from :app :to :core :kind :dependency}
                    {:from :core :to :ext_used :kind :dependency}]}"#,
    )
    .unwrap();
    let raw_scene = scene::document::compile_view(&raw_foreign_doc, &[], &[], &Value::Map(vec![]));
    let ext_iso = rect_of(&raw_scene, ":d0-ext_iso");
    let ext_used = rect_of(&raw_scene, ":d0-ext_used");
    let pkg = package_rect_of(&raw_scene, ":d0-view");
    assert!(pkg.bottom() < ext_iso.y && pkg.bottom() < ext_used.y);
    assert_same_horizontal_band(ext_used, ext_iso, "raw leveled connected vs isolated oval");
    assert!(
        ext_used.right() < ext_iso.x,
        "connected foreign oval precedes isolated foreign oval"
    );
}

#[test]
fn proposal_view_places_foreign_ovals_in_bottom_band_without_widening_layers() {
    let doc = scene::ir::read_document(
        r#"{:hierarchical true
            :title "ProposalForeign"
            :classes [{:id :util.helper :name "Helper"}
                      {:id :domain.core :name "Core"}
                      {:id :edge.iso :name "IsolatedAdapter"}
                      {:id :edge.api :name "Api"}
                      {:id :edge.store :name "Store"}
                      {:id :ext_a :name "AlphaExternalGatewayPkg" :foreign true}
                      {:id :ext_b :name "BravoExternalStoragePkg" :foreign true}
                      {:id :ext_c :name "CharlieExternalQueuePkg" :foreign true}
                      {:id :ext_d :name "DeltaExternalMetricsPkg" :foreign true}]
            :edges [{:from :edge.api :to :domain.core :kind :dependency}
                    {:from :edge.api :to :ext_c :kind :dependency}
                    {:from :edge.store :to :domain.core :kind :dependency}
                    {:from :domain.core :to :util.helper :kind :dependency :violating true}
                    {:from :domain.core :to :ext_a :kind :dependency}
                    {:from :domain.core :to :ext_b :kind :dependency}
                    {:from :edge.store :to :ext_c :kind :dependency}
                    {:from :domain.core :to :ext_d :kind :dependency}]
            :proposals [{:id :clean
                         :name "Clean"
                         :layers [{:id :domain :label "Domain" :nses [:domain.core]}
                                  {:id :edge :label "Edge"
                                   :nses [:edge.iso :edge.api :edge.store]}]}]}"#,
    )
    .unwrap();

    for (label, extra_edn) in [
        ("proposal-default", "{:proposal true}"),
        ("proposal-wide", "{:proposal true :wide true}"),
        (
            "proposal-wide-narrow",
            "{:proposal true :wide true :aspect 0.25}",
        ),
        (
            "proposal-wide-broad",
            "{:proposal true :wide true :aspect 5.0}",
        ),
    ] {
        let scene = scene::document::compile_view(&doc, &[], &[], &parse(extra_edn).unwrap());
        let p_edge = package_rect_of(&scene, ":proposal.edge");
        let p_domain = package_rect_of(&scene, ":proposal.domain");
        let api = rect_of(&scene, ":edge.api");
        let store = rect_of(&scene, ":edge.store");
        let iso = rect_of(&scene, ":edge.iso");
        let core = rect_of(&scene, ":domain.core");

        assert!(p_edge.bottom() < p_domain.y, "{label}: edge above domain");

        if label == "proposal-wide-narrow" {
            // `:aspect 0.25` (221.0px) wraps `:proposal.edge` internally while keeping isolated `:edge.iso`
            // trailing connected `:edge.api` / `:edge.store` strictly above `:proposal.domain`.
            assert!(
                horizontal_rows(&[api, store, iso]).len() > 1,
                "{label}: narrow aspect wraps overflowing edge layer internally"
            );
            assert!(
                api.bottom() < iso.y && store.bottom() < iso.y,
                "{label}: isolated :edge.iso trails connected adapters across wrapped rows"
            );
        } else {
            // Isolated component sits in its own layer band at the trailing end.
            assert_same_horizontal_band(api, store, &format!("{label}: api vs store"));
            assert_same_horizontal_band(store, iso, &format!("{label}: store vs iso"));
            assert!(
                api.right() < iso.x && store.right() < iso.x,
                "{label}: isolated :edge.iso trails :edge.api and :edge.store"
            );
        }

        // Foreign ovals form ONE horizontal band strictly below the innermost layer package.
        let mut ovals = foreign_ovals(&scene);
        assert_eq!(ovals.len(), 4, "{label}: all 4 foreign ovals present");
        ovals.sort_by(|a, b| a.1.x.partial_cmp(&b.1.x).unwrap());
        let foreign_band_w = ovals.last().unwrap().1.right() - ovals.first().unwrap().1.x;
        let max_pkg_w = p_edge.w.max(p_domain.w);
        assert!(
            foreign_band_w > max_pkg_w,
            "{label}: foreign band ({foreign_band_w:.1}) is wider than any layer package ({max_pkg_w:.1}), yet does not stretch layers"
        );
        for (id, r) in &ovals {
            assert!(
                p_domain.bottom() < r.y && core.bottom() < r.y,
                "{label}: foreign oval {id} (y={:.1}) must sit below innermost layer domain ({:.1})",
                r.y,
                p_domain.bottom()
            );
        }
        for pair in ovals.windows(2) {
            assert_same_horizontal_band(
                pair[0].1,
                pair[1].1,
                &format!("{label}: {} vs {}", pair[0].0, pair[1].0),
            );
        }

        // Dependencies from layers to foreign packages travel downward.
        for e in seq(get(&scene, "edges")) {
            let to_id = key(get(e, "to").unwrap());
            if ovals.iter().any(|(id, _)| id == &to_id) {
                let ps: Vec<[f64; 2]> = seq(get(e, "points")).iter().filter_map(vec2).collect();
                assert!(
                    ps.first().unwrap()[1] < ps.last().unwrap()[1],
                    "{label}: edge to foreign {to_id} points downward"
                );
            }
        }
    }

    // Decluttered proposal view (`:declutter :classes`) also places foreign ovals below the innermost layer.
    let collapsed = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :wide true :declutter :classes}").unwrap(),
    );
    let collapsed_domain = package_rect_of(&collapsed, ":proposal.domain");
    let collapsed_ovals = foreign_ovals(&collapsed);
    assert_eq!(collapsed_ovals.len(), 4);
    for (id, r) in &collapsed_ovals {
        assert!(
            collapsed_domain.bottom() < r.y,
            "decluttered proposal: foreign oval {id} sits below collapsed domain package"
        );
    }

    // Open-layer view stays consistent (isolated trailing, foreign oval below layer).
    let open_edge = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :open-layer :proposal.edge :wide true}").unwrap(),
    );
    let o_api = rect_of(&open_edge, ":edge.api");
    let o_store = rect_of(&open_edge, ":edge.store");
    let o_iso = rect_of(&open_edge, ":edge.iso");
    let o_ext = rect_of(&open_edge, ":ext_c");
    assert_same_horizontal_band(o_api, o_store, "open-layer api vs store");
    assert_same_horizontal_band(o_store, o_iso, "open-layer store vs iso");
    assert!(o_api.right() < o_iso.x && o_store.right() < o_iso.x);
    assert!(o_api.bottom().max(o_store.bottom()).max(o_iso.bottom()) < o_ext.y);
}

fn horizontal_rows(rects: &[Rect]) -> Vec<Vec<Rect>> {
    let mut rows: Vec<Vec<Rect>> = Vec::new();
    let mut sorted = rects.to_vec();
    sorted.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    for r in sorted {
        match rows.last_mut() {
            Some(row) if row.iter().any(|p| p.y < r.bottom() && r.y < p.bottom()) => {
                row.push(r);
            }
            _ => rows.push(vec![r]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    rows
}

fn assert_no_edge_crosses_unrelated_boxes(scene: &Value, context: &str) {
    let classes: Vec<(&Value, Rect)> = seq(get(scene, "classes"))
        .iter()
        .filter(|c| !flag(c, "dummy?"))
        .filter_map(|c| Some((get(c, "id")?, rect(c)?)))
        .collect();
    for e in seq(get(scene, "edges")) {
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
            assert!(
                !crosses,
                "{context}: {ends:?} (points={ps:?}) crosses {id:?} ({r:?})"
            );
        }
    }
}

#[test]
fn ultra_wide_flat_band_wraps_only_when_exceeding_canvas_width() {
    let mut classes = String::from(
        r#"{:id :entry :name "entry" :level 2}
           {:id :base :name "base" :level 0}"#,
    );
    let mut edges = String::from(r#"{:from :base :to :entry :kind :dependency :violating true}"#);
    for i in 0..12 {
        classes.push_str(&format!(" {{:id :peer{i} :name \"peer{i:02}\" :level 1}}"));
        edges.push_str(&format!(
            " {{:from :entry :to :peer{i} :kind :dependency}} \
              {{:from :peer{i} :to :base :kind :dependency}}"
        ));
    }
    let doc = scene::ir::read_document(&format!(
        r#"{{:hierarchical true
             :title "UltraWideFlat"
             :levels [[base] [{}] [entry]]
             :classes [{classes}]
             :edges [{edges}]}}"#,
        (0..12)
            .map(|i| format!("peer{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    ))
    .unwrap();

    let default_scene = scene::document::compile_view(&doc, &[], &[], &parse("{}").unwrap());
    let broad_scene =
        scene::document::compile_view(&doc, &[], &[], &parse("{:wide true :aspect 4.0}").unwrap());
    let wide_scene = scene::document::compile_view(&doc, &[], &[], &parse("{:wide true}").unwrap());
    let narrow_scene =
        scene::document::compile_view(&doc, &[], &[], &parse("{:wide true :aspect 0.8}").unwrap());

    let peer_ids: Vec<String> = (0..12).map(|i| format!(":peer{i}")).collect();
    let expected_bands = band_membership(&default_scene);
    assert_eq!(3, expected_bands.len());

    // Default and wide-enough canvas keep the level-1 band as a single row at natural width.
    for (label, scene) in [("default", &default_scene), ("broad", &broad_scene)] {
        assert_descending_disjoint_bands(scene, label);
        assert_eq!(expected_bands, band_membership(scene), "{label}: bands");
        let peer_rects: Vec<Rect> = peer_ids.iter().map(|id| rect_of(scene, id)).collect();
        let rows = horizontal_rows(&peer_rects);
        assert_eq!(1, rows.len(), "{label}: fits on one horizontal row");
        assert_eq!(12, rows[0].len(), "{label}: all peers on one row");
        for pair in rows[0].windows(2) {
            assert!(
                pair[0].right() <= pair[1].x,
                "{label}: boxes in row do not overlap"
            );
        }
    }

    // Default wide canvas (~1220px wide) wraps the 12-box band (~1880px wide) strictly within level 1.
    let mut prev_rows = 1usize;
    for (label, scene) in [("wide", &wide_scene), ("narrow", &narrow_scene)] {
        assert_descending_disjoint_bands(scene, label);
        assert_eq!(
            expected_bands,
            band_membership(scene),
            "{label}: wrapping never alters band membership or level order"
        );
        assert_no_edge_crosses_unrelated_boxes(scene, label);

        let entry = rect_of(scene, ":entry");
        let base = rect_of(scene, ":base");
        let peer_rects: Vec<Rect> = peer_ids.iter().map(|id| rect_of(scene, id)).collect();
        let rows = horizontal_rows(&peer_rects);
        assert!(
            rows.len() >= 2 && rows.len() >= prev_rows,
            "{label}: overflowing band wraps within level 1 (rows={}, prev={prev_rows})",
            rows.len()
        );
        prev_rows = rows.len();

        for row in &rows {
            for pair in row.windows(2) {
                assert!(
                    pair[0].right() <= pair[1].x,
                    "{label}: boxes inside a wrapped row do not overlap"
                );
            }
        }
        for pair in rows.windows(2) {
            let upper_bottom = pair[0].iter().map(|r| r.bottom()).fold(0.0, f64::max);
            let lower_top = pair[1].iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
            let inner_gap = lower_top - upper_bottom;
            assert!(
                inner_gap > 0.0,
                "{label}: wrapped rows inside band stay vertically separated ({inner_gap:.1})"
            );
            let top_gap =
                rows[0].iter().map(|r| r.y).fold(f64::INFINITY, f64::min) - entry.bottom();
            let bot_gap = base.y
                - rows
                    .last()
                    .unwrap()
                    .iter()
                    .map(|r| r.bottom())
                    .fold(0.0, f64::max);
            assert!(
                top_gap > inner_gap && bot_gap > inner_gap,
                "{label}: inter-level gaps ({top_gap:.1}, {bot_gap:.1}) exceed intra-band wrap gap ({inner_gap:.1})"
            );
        }

        assert_directed_vertical_edges(scene, label);
    }
}

#[test]
fn ultra_wide_band_prefers_intra_level_sublayer_boundaries_when_wrapping() {
    // Level 1 contains a 4-tier intra-level dependency chain (raw_sub = 3, 2, 1, 0):
    // a0..a3 -> b0..b3 -> c0..c1 -> d0..d1, flanked by level 2 (:top) and level 0 (:u0, :u1 -> :v0..:v9).
    let mut classes = String::from(r#"{:id :top :name "top" :level 2}"#);
    let mut edges = String::new();
    let mut level1_members = Vec::new();
    for i in 0..4 {
        classes.push_str(&format!(
            " {{:id :a{i} :name \"subA{i}\" :level 1}} {{:id :b{i} :name \"subB{i}\" :level 1}}"
        ));
        level1_members.push(format!("a{i}"));
        level1_members.push(format!("b{i}"));
        edges.push_str(&format!(
            " {{:from :top :to :a{i} :kind :dependency}} \
              {{:from :a{i} :to :b{i} :kind :dependency}}"
        ));
    }
    for i in 0..2 {
        classes.push_str(&format!(
            " {{:id :c{i} :name \"subC{i}\" :level 1}} {{:id :d{i} :name \"subD{i}\" :level 1}}"
        ));
        level1_members.push(format!("c{i}"));
        level1_members.push(format!("d{i}"));
        edges.push_str(&format!(
            " {{:from :b{i} :to :c{i} :kind :dependency}} \
              {{:from :b{} :to :c{i} :kind :dependency}} \
              {{:from :c{i} :to :d{i} :kind :dependency}}",
            i + 2
        ));
    }
    // Level 0 combines a narrow upper sublayer (u0..u1) with an overflowing lower sublayer (v0..v9).
    let mut level0_members = Vec::new();
    for i in 0..2 {
        classes.push_str(&format!(" {{:id :u{i} :name \"up{i}\" :level 0}}"));
        level0_members.push(format!("u{i}"));
        edges.push_str(&format!(
            " {{:from :d{i} :to :u{i} :kind :dependency}} \
              {{:from :u{i} :to :v0 :kind :dependency}}"
        ));
    }
    for i in 0..10 {
        classes.push_str(&format!(" {{:id :v{i} :name \"leaf{i:02}\" :level 0}}"));
        level0_members.push(format!("v{i}"));
        edges.push_str(&format!(
            " {{:from :u{} :to :v{i} :kind :dependency}}",
            i % 2
        ));
    }

    let doc = scene::ir::read_document(&format!(
        r#"{{:hierarchical true
             :title "SublayerWrap"
             :levels [[{}] [{}] [top]]
             :classes [{classes}]
             :edges [{edges}]}}"#,
        level0_members.join(" "),
        level1_members.join(" "),
    ))
    .unwrap();

    let default_scene = scene::document::compile_view(&doc, &[], &[], &parse("{}").unwrap());
    let broad_scene =
        scene::document::compile_view(&doc, &[], &[], &parse("{:wide true :aspect 4.0}").unwrap());
    let wide_scene = scene::document::compile_view(&doc, &[], &[], &parse("{:wide true}").unwrap());

    let expected_bands = band_membership(&default_scene);
    assert_eq!(3, expected_bands.len());

    // Broad aspect leaves level 0's 10-node sublayer on 1 row and merged level-1 top tiers unsplit.
    assert_descending_disjoint_bands(&broad_scene, "broad");
    assert_eq!(
        expected_bands,
        band_membership(&broad_scene),
        "broad: bands"
    );
    let broad_v_rects: Vec<Rect> = (0..10)
        .map(|i| rect_of(&broad_scene, &format!(":v{i}")))
        .collect();
    assert_eq!(
        1,
        horizontal_rows(&broad_v_rects).len(),
        "broad: v0..v9 fit 1 row"
    );

    // Default wide canvas (~1220px):
    // 1. Over-wide top clamped tier (a0..a3 + b0..b3 = 1240px) breaks cleanly at sublayers() boundary: all a's strictly above all b's!
    // 2. Over-wide v0..v9 wraps inside level 0 strictly below u0..u1.
    assert_descending_disjoint_bands(&wide_scene, "wide");
    assert_eq!(expected_bands, band_membership(&wide_scene), "wide: bands");
    assert_no_edge_crosses_unrelated_boxes(&wide_scene, "wide");

    let a_rects: Vec<Rect> = (0..4)
        .map(|i| rect_of(&wide_scene, &format!(":a{i}")))
        .collect();
    let b_rects: Vec<Rect> = (0..4)
        .map(|i| rect_of(&wide_scene, &format!(":b{i}")))
        .collect();
    let c_rects: Vec<Rect> = (0..2)
        .map(|i| rect_of(&wide_scene, &format!(":c{i}")))
        .collect();
    let d_rects: Vec<Rect> = (0..2)
        .map(|i| rect_of(&wide_scene, &format!(":d{i}")))
        .collect();
    assert_eq!(
        1,
        horizontal_rows(&a_rects).len(),
        "all a0..a3 share one row"
    );
    assert_eq!(
        1,
        horizontal_rows(&b_rects).len(),
        "all b0..b3 share one row"
    );
    assert!(
        a_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max)
            < b_rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
        "sublayers() split puts entire caller tier a0..a3 strictly above b0..b3"
    );
    assert!(
        b_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max)
            < c_rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
        "b0..b3 strictly above c0..c1"
    );
    assert!(
        c_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max)
            < d_rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
        "c0..c1 strictly above d0..d1"
    );

    let u_rects: Vec<Rect> = (0..2)
        .map(|i| rect_of(&wide_scene, &format!(":u{i}")))
        .collect();
    let v_rects: Vec<Rect> = (0..10)
        .map(|i| rect_of(&wide_scene, &format!(":v{i}")))
        .collect();
    assert_eq!(1, horizontal_rows(&u_rects).len(), "u0..u1 stay on 1 row");
    let v_rows = horizontal_rows(&v_rects);
    assert!(v_rows.len() >= 2, "v0..v9 wrap inside level 0");
    assert!(
        u_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max)
            < v_rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
        "u0..u1 sit above all wrapped v0..v9 rows"
    );

    // Inter-level gap remains strictly larger than intra-band sublayer/wrap gaps.
    let subrow_gap = b_rects[0].y - a_rects[0].bottom();
    let top_gap = a_rects[0].y - rect_of(&wide_scene, ":top").bottom();
    let mid_bot_gap = u_rects[0].y - d_rects[0].bottom();
    assert!(
        top_gap > subrow_gap && mid_bot_gap > subrow_gap,
        "inter-level gaps ({top_gap:.1}, {mid_bot_gap:.1}) > subrow gap ({subrow_gap:.1})"
    );
    assert!(
        seq(get(&wide_scene, "edges"))
            .iter()
            .all(|e| !flag(e, "violating")),
        "fixture has only downward dependencies"
    );
    assert_directed_vertical_edges(&wide_scene, "wide");
}

#[test]
fn proposal_view_and_open_layer_wrap_ultra_wide_bands_within_their_layer() {
    let mut classes = String::from(
        r#"{:id :edge.http :name "HttpAdapter"}
           {:id :domain.model :name "DomainModel"}
           {:id :app.sub0 :name "SubFlowZero"}
           {:id :app.sub1 :name "SubFlowOne"}"#,
    );
    let mut edges = String::from(
        r#"{:from :app.sub0 :to :domain.model :kind :dependency}
           {:from :app.sub1 :to :domain.model :kind :dependency}
           {:from :domain.model :to :edge.http :kind :dependency}"#,
    );
    let mut usecase_nses = Vec::new();
    for i in 0..12 {
        classes.push_str(&format!(
            " {{:id :app.u{i} :name \"UseCaseHandler{i:02}\"}}"
        ));
        usecase_nses.push(format!(":app.u{i}"));
        edges.push_str(&format!(
            " {{:from :edge.http :to :app.u{i} :kind :dependency}} \
              {{:from :app.u{i} :to :app.sub{} :kind :dependency}}",
            i % 2
        ));
    }
    usecase_nses.push(":app.sub0".into());
    usecase_nses.push(":app.sub1".into());
    let doc = scene::ir::read_document(&format!(
        r#"{{:hierarchical true
             :title "WideProposal"
             :classes [{classes}]
             :edges [{edges}]
             :proposals [{{:id :clean
                           :name "Clean"
                           :layers [{{:id :core :label "Core" :nses [:domain.model]}}
                                    {{:id :usecases :label "UseCases" :nses [{}]}}
                                    {{:id :adapters :label "Adapters" :nses [:edge.http]}}]}}]}}"#,
        usecase_nses.join(" ")
    ))
    .unwrap();

    let default_scene =
        scene::document::compile_view(&doc, &[], &[], &parse("{:proposal true}").unwrap());
    let broad_scene = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :wide true :aspect 4.0}").unwrap(),
    );
    let wide_scene = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :wide true}").unwrap(),
    );
    let narrow_scene = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :wide true :aspect 0.8}").unwrap(),
    );

    let expected_bands = band_membership(&default_scene);
    assert_eq!(3, expected_bands.len());

    let uc_ids: Vec<String> = (0..12).map(|i| format!(":app.u{i}")).collect();
    for (label, scene) in [("default", &default_scene), ("broad", &broad_scene)] {
        assert_descending_disjoint_bands(scene, label);
        assert_eq!(expected_bands, band_membership(scene), "{label}: bands");
        let uc_rects: Vec<Rect> = uc_ids.iter().map(|id| rect_of(scene, id)).collect();
        assert_eq!(
            1,
            horizontal_rows(&uc_rects).len(),
            "{label}: 12 usecases fit 1 row when width suffices"
        );
    }

    let mut prev_rows = 1usize;
    for (label, scene) in [("wide", &wide_scene), ("narrow", &narrow_scene)] {
        assert_descending_disjoint_bands(scene, label);
        assert_eq!(
            expected_bands,
            band_membership(scene),
            "{label}: proposal wrapping preserves layer membership & order"
        );
        assert_no_edge_crosses_unrelated_boxes(scene, label);

        let uc_rects: Vec<Rect> = uc_ids.iter().map(|id| rect_of(scene, id)).collect();
        let rows = horizontal_rows(&uc_rects);
        assert!(
            rows.len() >= 2 && rows.len() >= prev_rows,
            "{label}: overflowing proposal layer wraps within UseCases (rows={}, prev={prev_rows})",
            rows.len()
        );
        prev_rows = rows.len();

        let sub_top = rect_of(scene, ":app.sub0")
            .y
            .min(rect_of(scene, ":app.sub1").y);
        let uc_bottom = uc_rects.iter().map(|r| r.bottom()).fold(0.0, f64::max);
        assert!(
            uc_bottom < sub_top,
            "{label}: wrapped UseCases caller rows stay above intra-layer sub0/sub1"
        );
        let http = rect_of(scene, ":edge.http");
        let model = rect_of(scene, ":domain.model");
        assert!(
            http.bottom() < uc_rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min),
            "{label}: Adapters strictly above wrapped UseCases"
        );
        assert!(
            rect_of(scene, ":app.sub0")
                .bottom()
                .max(rect_of(scene, ":app.sub1").bottom())
                < model.y,
            "{label}: UseCases strictly above Core"
        );

        assert_directed_vertical_edges(scene, label);
    }

    let open_wide = scene::document::compile_view(
        &doc,
        &[],
        &[],
        &parse("{:proposal true :open-layer :proposal.usecases :wide true}").unwrap(),
    );
    assert_eq!(
        get(get(&open_wide, "diagram").unwrap(), "direction").and_then(local_name),
        Some("tb")
    );
    let open_uc: Vec<Rect> = uc_ids.iter().map(|id| rect_of(&open_wide, id)).collect();
    assert!(
        horizontal_rows(&open_uc).len() >= 2,
        "open-layer UseCases also wraps overflowing band internally"
    );
    assert!(
        open_uc.iter().map(|r| r.bottom()).fold(0.0, f64::max)
            < rect_of(&open_wide, ":app.sub0")
                .y
                .min(rect_of(&open_wide, ":app.sub1").y),
        "open-layer wrapped rows preserve intra-layer sublayer order"
    );
}
