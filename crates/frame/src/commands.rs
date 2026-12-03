use edn::Value;
use edn::record::{flag, get, local_name, seq};
use scene::document::ViewState;
use scene::highlight::Highlight;
use scene::{Rect, vec2};
use serde_json::{Value as Json, json};

use crate::frame::{f32n, id_json, marker_json, point, rect_json, role_json};
use crate::lod;
use crate::strings::Lang;
use crate::theme::{self, Role, fonts};

pub const PAD: f64 = 12.0;
pub const PACKAGE_TITLE_RESERVE: f64 = 48.0;
pub const NO_DATA_STRIP: f64 = 12.0;

#[derive(Debug, Clone, PartialEq)]
pub struct PopupRow {
    pub text: String,
    pub violating: bool,
    pub color: Role,
}

fn push_quality(
    out: &mut Vec<Json>,
    c: &Value,
    owner: &str,
    owner_id: Option<&Value>,
    dimmed: bool,
) {
    let Some(r) = Rect::from_value(get(c, "rect").unwrap_or(&Value::Nil)) else {
        return;
    };
    let rating = scene::rating(c);
    let bounds = rect_json(&r);
    let cid = id_json(get(c, "id"));
    let oid = id_json(owner_id);
    for (i, (b, g)) in [
        (rating.crap, rating.crap_grade),
        (rating.mutation, rating.mutation_grade),
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y, radius) = if owner == "class" {
            (r.right() - 6.0, r.y + 9.0 + i as f64 * 12.0, 5.0)
        } else {
            (r.right() - 24.0 + i as f64 * 14.0, r.y + 10.0, 6.0)
        };
        out.push(json!({
            "kind": "quality", "lod": "frames", "bounds": bounds,
            "id": cid, "owner": oid, "of": owner,
            "text": if i == 0 { "C" } else { "M" },
            "band": b.name(), "grade": g, "center": [x, y], "radius": radius,
            "fill": role_json(Role::QualityFill(Some(g))),
            "stroke": role_json(Role::QualityStroke(Some(g))),
            "ink": role_json(Role::Marker),
            "dimmed": dimmed,
        }));
    }
}

enum Slot {
    Rule {
        y: f64,
    },
    Text {
        role: String,
        italic: bool,
        bold: bool,
        center: bool,
        x: f64,
        y: f64,
        text: String,
        size: f64,
        top: f64,
        h: f64,
        max_w: f64,
        ink: Role,
    },
}

fn text_slots(c: &Value, r: Rect, unmeasured: bool) -> Vec<Slot> {
    let (x, ry, w, h) = (r.x, r.y, r.w, r.h);
    let mut out = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    let mut y = ry + 16.0;
    let mut run_top = ry + if get(c, "level").is_some() { 14.0 } else { 4.0 };
    let stereo = local_name(get(c, "stereotype").unwrap_or(&Value::Nil)).unwrap_or_default();
    let contents_len = match get(c, "contents") {
        Some(Value::Vector(v)) => v.len(),
        _ => 0,
    };
    let flush = |out: &mut [Slot], run: &mut Vec<usize>, run_top: f64, run_bottom: f64| {
        if !run.is_empty() {
            let total: f64 = run
                .iter()
                .map(|&i| match out[i] {
                    Slot::Text { size, .. } => size,
                    _ => 0.0,
                })
                .sum();
            let avail = run_bottom - run_top;
            let k = (avail / total).min(1.0);
            let gap = (avail - total * k) / (run.len() as f64 + 1.0);
            let mut top = run_top + gap;
            for &i in run.iter() {
                if let Slot::Text {
                    size,
                    top: t,
                    h: hh,
                    max_w,
                    x: tx,
                    bold,
                    italic,
                    ..
                } = &mut out[i]
                {
                    *t = top;
                    *hh = *size * k;
                    let overhang =
                        *size * (if *bold { 0.05 } else { 0.0 } + if *italic { 0.2 } else { 0.0 });
                    *max_w = w - 2.0 * PAD + overhang;
                    *tx = x + PAD - overhang / 2.0;
                    top += *size * k + gap;
                }
            }
        }
        run.clear();
    };
    for line in seq(get(c, "lines")) {
        let kind = local_name(get(line, "kind").unwrap_or(&Value::Nil)).unwrap_or_default();
        if kind == "rule" {
            flush(&mut out, &mut run, run_top, y - 5.0);
            out.push(Slot::Rule { y: y - 4.0 });
            run_top = y - 3.0;
            y += 12.0;
        } else {
            let italic = kind == "name"
                && ((!stereo.is_empty() && stereo != "class")
                    || edn::record::is_true(c, "drill?")
                    || contents_len > 0);
            let size = fonts::CANVAS as f64;
            out.push(Slot::Text {
                role: kind.to_owned(),
                italic,
                bold: kind == "name",
                center: kind == "name",
                x: x + PAD,
                y,
                text: edn::record::text(get(line, "text").unwrap_or(&Value::Nil))
                    .unwrap_or_default()
                    .to_owned(),
                size,
                top: y,
                h: size,
                max_w: w - 2.0 * PAD,
                ink: match kind {
                    "crap" => Role::Accent,
                    "stereo" => Role::Muted,
                    _ => Role::Ink,
                },
            });
            run.push(out.len() - 1);
            y += 18.0;
        }
    }
    let bottom = ry + h - 4.0 - if unmeasured { NO_DATA_STRIP } else { 0.0 };
    flush(&mut out, &mut run, run_top, bottom);
    out
}

fn marked(view_hit: Option<&Value>, kind: &str, id: Option<&Value>) -> bool {
    view_hit.is_some_and(|hit| {
        local_name(get(hit, "kind").unwrap_or(&Value::Nil)).unwrap_or_default() == kind
            && get(hit, "id") == id
    })
}

fn push_layer_bands(out: &mut Vec<Json>, scene: &Value) {
    let label_size = fonts::LEVEL as f64;
    let muted = role_json(Role::Muted);
    for lb in seq(get(scene, "layer-bands")) {
        let (Some(label), Some(from), Some(to), Some(at)) = (
            get(lb, "label").and_then(edn::record::text),
            get(lb, "from").and_then(vec2),
            get(lb, "to").and_then(vec2),
            get(lb, "at").and_then(vec2),
        ) else {
            continue;
        };
        let rule_bounds = Rect::new(
            from[0].min(to[0]),
            from[1].min(to[1]) - 1.0,
            (to[0] - from[0]).abs().max(1.0),
            2.0,
        );
        out.push(json!({
            "kind": "rule", "lod": "full",
            "bounds": rect_json(&rule_bounds),
            "owner": Json::Null,
            "from": point(&from), "to": point(&to),
            "stroke": muted, "dimmed": false,
        }));
        let label_bounds = Rect::new(
            at[0],
            at[1],
            estimate_w(label, label_size).max(1.0),
            label_size,
        );
        out.push(json!({
            "kind": "level", "lod": "full",
            "bounds": rect_json(&label_bounds),
            "owner": Json::Null,
            "text": label, "at": point(&at),
            "size": label_size, "ink": muted, "dimmed": false,
        }));
    }
}

pub fn world(
    scene: &Value,
    selected: Option<&Value>,
    hover: Option<&Value>,
    lang: Lang,
) -> Vec<Json> {
    let h = Highlight::new(scene, selected, hover);
    let hover_id = h.hover.clone();
    let mut out = Vec::new();
    push_layer_bands(&mut out, scene);
    for p in seq(get(scene, "packages")) {
        let Some(pr) = Rect::from_value(get(p, "rect").unwrap_or(&Value::Nil)) else {
            continue;
        };
        let rating = scene::rating(p);
        let id = get(p, "id");
        let count = seq(get(scene, "classes"))
            .iter()
            .filter(|c| get(c, "package") == id && scene::rating(c).missing)
            .count() as i64;
        let g = rating.grade();
        let is_selected = marked(selected, "package", id);
        let is_related = id.is_some_and(|id| h.related(id));
        let dimmed = id.is_some_and(|id| h.dimmed(id));
        let text = match get(p, "title").or_else(|| get(p, "label")) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => local_name(v).unwrap_or_default().to_owned(),
            None => String::new(),
        };
        let stroke = if is_selected {
            Role::Selected
        } else if is_related {
            Role::DependencyChain
        } else {
            Role::PackageStroke(g)
        };
        let prj = rect_json(&pr);
        out.push(json!({
            "kind": "package", "lod": "blocks", "bounds": prj,
            "id": id_json(id), "rect": prj, "text": text,
            "band": rating.band().name(), "grade": g,
            "size": fonts::CANVAS as f64,
            "maxW": pr.w - PACKAGE_TITLE_RESERVE + fonts::CANVAS as f64 * 0.2,
            "missing": count > 0, "missingCount": count,
            "fill": role_json(Role::PackageFill(g)),
            "stroke": role_json(stroke),
            "strokeWidth": f32n(if is_selected { theme::widths::SELECTED } else { theme::widths::PACKAGE }),
            "ink": role_json(Role::Accent),
            "selected": is_selected, "related": is_related, "dimmed": dimmed,
        }));
        push_quality(&mut out, p, "package", None, false);
    }
    for c in seq(get(scene, "classes")) {
        let Some(r) = Rect::from_value(get(c, "rect").unwrap_or(&Value::Nil)) else {
            continue;
        };
        let rating = scene::rating(c);
        let id = get(c, "id");
        let unmeasured = rating.missing;
        let g = rating.class_grade();
        let dimmed = id.is_some_and(|id| h.dimmed(id));
        let is_selected = h.focus.is_some() && h.focus.as_ref() == id;
        let is_related = id.is_some_and(|id| h.related(id));
        let shape = local_name(get(c, "shape").unwrap_or(&Value::Nil)).unwrap_or_default();
        let rj = rect_json(&r);
        let oid = id_json(id);
        let stroke = if is_selected {
            Role::Selected
        } else if is_related {
            Role::DependencyChain
        } else {
            Role::QualityStroke(g)
        };
        out.push(json!({
            "kind": "class", "lod": "blocks", "bounds": rj,
            "id": oid, "owner": oid, "rect": rj, "shape": shape,
            "band": rating.band().name(), "grade": g, "missing": unmeasured,
            "fill": role_json(Role::QualityFill(g)),
            "stroke": role_json(stroke),
            "strokeWidth": f32n(if is_selected { theme::widths::SELECTED } else { theme::widths::CLASS }),
            "selected": is_selected,
            "hovered": hover_id.is_some() && hover_id.as_ref() == id,
            "related": is_related, "dimmed": dimmed,
        }));
        push_quality(&mut out, c, "class", id, dimmed);
        let stereo = local_name(get(c, "stereotype").unwrap_or(&Value::Nil)).unwrap_or_default();
        let level = get(c, "level").map(|level| match level {
            Value::Integer(n) => n.to_string(),
            Value::Float(x) => format!("{x}"),
            _ => local_name(level).unwrap_or_default().to_owned(),
        });
        if stereo == "abstract" || stereo == "interface" {
            let mx = r.x
                + 4.0
                + level
                    .as_deref()
                    .map_or(0.0, |t| estimate_w(t, fonts::LEVEL as f64) + 3.0);
            out.push(json!({
                "kind": "marker", "lod": "full", "bounds": rj, "owner": oid,
                "text": if stereo == "abstract" { "α" } else { "I" },
                "at": [mx, r.y + 3.0], "size": fonts::MARKER as f64,
                "ink": role_json(Role::Marker), "dimmed": dimmed,
            }));
        }
        if let Some(level) = level {
            out.push(json!({
                "kind": "level", "lod": "full", "bounds": rj, "owner": oid,
                "text": level, "at": [r.x + 4.0, r.y + 3.0],
                "size": fonts::LEVEL as f64, "ink": role_json(Role::Muted), "dimmed": dimmed,
            }));
        }
        let slots = text_slots(c, r, unmeasured);
        if let Some(Slot::Text { top, h: sh, .. }) = slots
            .iter()
            .find(|s| matches!(s, Slot::Text { role, .. } if role == "name"))
        {
            let by = (r.bottom() - 2.0).min(top + sh + 1.0);
            out.push(json!({
                "kind": "band", "lod": "full", "bounds": rj, "owner": oid,
                "from": [r.x + 6.0, by], "to": [r.x + r.w - 6.0, by],
                "stroke": role_json(Role::QualityStroke(g)), "dimmed": dimmed,
            }));
        }
        let lines = seq(get(c, "lines"));
        for (i, slot) in slots.into_iter().enumerate() {
            match slot {
                Slot::Rule { y } => out.push(json!({
                    "kind": "rule", "lod": "full",
                    "bounds": rect_json(&Rect::new(r.x, y - 1.0, r.w, 2.0)),
                    "owner": oid,
                    "from": [r.x + 6.0, y], "to": [r.x + r.w - 6.0, y],
                    "stroke": role_json(Role::QualityStroke(g)), "dimmed": dimmed,
                })),
                Slot::Text {
                    role,
                    italic,
                    bold,
                    center,
                    x,
                    y,
                    text,
                    size,
                    top,
                    h: sh,
                    max_w,
                    ink,
                } => {
                    if role == "child"
                        && marked(selected, "child", lines.get(i).and_then(|l| get(l, "id")))
                    {
                        let wr = rect_json(&Rect::new(r.x + 5.0, top - 1.0, r.w - 10.0, sh));
                        out.push(json!({
                            "kind": "child-wash", "lod": "full", "bounds": wr, "owner": oid,
                            "rect": wr, "marker": marker_json(&theme::row_marker()), "dimmed": dimmed,
                        }));
                    }
                    let is_name = role == "name";
                    out.push(json!({
                        "kind": "text",
                        "lod": if is_name { "frames" } else { "full" },
                        "bounds": rect_json(&Rect::new(x, y, r.w, size + 4.0)),
                        "owner": oid, "line": role, "text": text,
                        "x": x, "top": top, "slot": sh, "size": size, "maxW": max_w,
                        "italic": italic, "bold": bold, "center": center,
                        "ink": role_json(ink), "dimmed": dimmed && !is_name,
                    }));
                }
            }
        }
        for dir in ["in", "out"] {
            for p in seq(get(c, &format!("{dir}-ports"))) {
                let Some(pr) = Rect::from_value(get(p, "rect").unwrap_or(&Value::Nil)) else {
                    continue;
                };
                let px = pr.cx();
                let bx = (r.x + 6.0).max(px.min(r.right() - 6.0));
                let (behind, tip) = if dir == "in" {
                    ([px, pr.bottom()], [bx, r.y])
                } else {
                    ([bx, r.bottom()], [px, pr.y])
                };
                let lb = Rect::new(
                    behind[0].min(tip[0]),
                    behind[1].min(tip[1]),
                    (behind[0] - tip[0]).abs().max(1.0),
                    (behind[1] - tip[1]).abs().max(1.0),
                );
                out.push(json!({
                    "kind": "port-link", "lod": "full", "bounds": rect_json(&lb), "owner": oid,
                    "behind": point(&behind), "tip": point(&tip),
                    "stroke": role_json(Role::PortLink), "dimmed": dimmed,
                }));
                let is_marked = marked(selected, "port", get(p, "id"));
                let prj = rect_json(&pr);
                let text = match get(p, "name") {
                    Some(Value::String(s)) => s.clone(),
                    _ => local_name(get(p, "id").unwrap_or(&Value::Nil))
                        .unwrap_or_default()
                        .to_owned(),
                };
                out.push(json!({
                    "kind": "port", "lod": "full", "bounds": prj,
                    "id": id_json(get(p, "id")), "owner": oid, "rect": prj,
                    "text": text, "marked": is_marked,
                    "fill": role_json(if is_marked { Role::PortFillMarked } else { Role::PortFill }),
                    "stroke": role_json(if is_marked { Role::Selected } else { Role::PortOutline }),
                    "strokeWidth": f32n(if is_marked { theme::widths::PORT_ON } else { theme::widths::PORT }),
                    "ink": role_json(if is_marked { Role::Ink } else { Role::Muted }),
                    "dimmed": dimmed,
                }));
            }
        }
        if unmeasured && shape != "oval" {
            out.push(json!({
                "kind": "no-data", "lod": "full", "bounds": rj, "owner": oid,
                "text": lang.text().no_data, "right": r.right() - PAD,
                "y": r.bottom() - NO_DATA_STRIP - 2.0, "size": fonts::LEVEL as f64,
                "ink": role_json(Role::NoData), "dimmed": dimmed,
            }));
        }
    }
    out
}

fn edge_violating(e: &Value) -> bool {
    flag(e, "violating") || seq(get(e, "deps")).iter().any(|dep| flag(dep, "violating"))
}

fn edge_style(violating: bool, hovered: bool, chain: bool) -> (Role, f32) {
    use theme::widths as W;
    match (violating, hovered, chain) {
        (true, true, _) => (Role::ViolationHot, W::EDGE_VIOLATING_HOT),
        (true, false, true) => (Role::ViolationHot, W::EDGE_VIOLATING),
        (true, false, false) => (Role::Violation, W::EDGE_VIOLATING),
        (false, true, _) => (Role::RelationHover, W::EDGE),
        (false, false, true) => (Role::DependencyChain, W::EDGE),
        (false, false, false) => (Role::Relation, W::EDGE),
    }
}

fn points_of(v: Option<&Value>) -> Vec<[f64; 2]> {
    seq(v).iter().filter_map(vec2).collect()
}

pub fn edges(scene: &Value, selected: Option<&Value>, hover: Option<&Value>) -> Vec<Json> {
    let h = Highlight::new(scene, selected, hover);
    let mut out = Vec::new();
    if get(scene, "diagram").is_some_and(|d| flag(d, "hide-edges")) {
        for ind in seq(get(scene, "dep-indicators")) {
            let points = points_of(get(ind, "triangle"));
            if points.len() != 3 {
                continue;
            }
            let violating = flag(ind, "violating");
            out.push(json!({
                "kind": "indicator", "lod": "frames",
                "id": id_json(get(ind, "id")),
                "points": points.iter().map(point).collect::<Vec<_>>(),
                "violating": violating,
                "fill": role_json(if violating { Role::Violation } else { Role::Indicator }),
                "dimmed": get(ind, "id").is_some_and(|id| h.dimmed(id)),
            }));
        }
        return out;
    }
    for e in seq(get(scene, "edges")) {
        let chain = h.on_chain(e);
        let hot = h.hot(e, hover);
        let warm = !hot && h.warm(e);
        let hovered = hot || warm;
        let dimmed = h.focus.is_some() && !hovered && !chain;
        let (color, width) = edge_style(edge_violating(e), hovered, chain);
        let from = id_json(get(e, "from"));
        let to = id_json(get(e, "to"));
        for ps in seq(get(e, "strokes")) {
            let pts: Vec<Json> = points_of(Some(ps)).iter().map(point).collect();
            out.push(json!({
                "kind": "stroke", "lod": "frames",
                "from": from, "to": to, "points": pts,
                "stroke": role_json(color), "width": f32n(width),
                "hot": hot, "warm": warm, "dimmed": dimmed,
            }));
        }
        if let (Some(head), Some(tip), Some(behind)) = (
            get(e, "head"),
            vec2(get(e, "tip").unwrap_or(&Value::Nil)),
            vec2(get(e, "behind").unwrap_or(&Value::Nil)),
        ) {
            let head = local_name(head).unwrap_or_default();
            let fill = if head == "diamond-fill" {
                Role::Ink
            } else {
                Role::Canvas
            };
            out.push(json!({
                "kind": "head", "lod": "full",
                "from": from, "to": to, "head": head,
                "tip": point(&tip), "behind": point(&behind),
                "stroke": role_json(color), "fill": role_json(fill),
                "width": f32n(width), "hot": hot, "warm": warm, "dimmed": dimmed,
            }));
        }
    }
    out
}

pub fn estimate_w(text: &str, size: f64) -> f64 {
    scene::text_w(Some(text)) / 16.0 * size
}

pub fn popup(state: &ViewState, width: f64, height: f64) -> Option<Json> {
    if state.waiting {
        return None;
    }
    let rows = hover_rows(state);
    let (mx, my) = state.pointer?;
    if rows.is_empty() {
        return None;
    }
    let tw = rows.iter().fold(40.0f64, |acc, r| {
        acc.max(estimate_w(&r.text, fonts::BODY as f64))
    });
    let w = (tw + 16.0).min((16.0f64).max(width - 16.0));
    let h = 16.0 + rows.len() as f64 * (fonts::BODY as f64 + 2.0);
    let x = (8.0f64).max(mx.min(width - w - 8.0));
    let mut y = my + 16.0;
    if y + h > height {
        y = (8.0f64).max(my - h - 8.0);
    }
    let rows_json: Vec<Json> = rows
        .iter()
        .map(|row| json!({"text": row.text, "violating": row.violating, "ink": role_json(row.color)}))
        .collect();
    Some(json!({
        "kind": "popup",
        "rect": {"x": x, "y": y, "w": w, "h": h},
        "fill": role_json(Role::Popup),
        "border": role_json(Role::Line),
        "rows": rows_json,
    }))
}

fn hover_rows(state: &ViewState) -> Vec<PopupRow> {
    let hover_kind = state
        .hover
        .as_ref()
        .and_then(|hv| get(hv, "kind"))
        .and_then(local_name)
        .unwrap_or_default();
    let deps = state.hover.as_ref().and_then(|hv| get(hv, "deps"));
    if (hover_kind == "edge" || hover_kind == "dep")
        && let Some(Value::Vector(deps)) = deps
        && !deps.is_empty()
    {
        dependency_rows(deps)
    } else if hover_kind == "class" && lod::tier(state.zoom) != lod::Tier::Full {
        let id = state.hover.as_ref().and_then(|hv| get(hv, "id"));
        seq(get(&state.scene, "classes"))
            .iter()
            .find(|c| get(c, "id") == id)
            .and_then(|c| get(c, "name"))
            .and_then(edn::record::text)
            .map(|text| {
                vec![PopupRow {
                    text: text.to_owned(),
                    violating: false,
                    color: Role::Ink,
                }]
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

pub(crate) fn dependency_rows(deps: &[Value]) -> Vec<PopupRow> {
    let mut rows: Vec<PopupRow> = deps
        .iter()
        .map(|d| {
            let from = local_name(get(d, "from").unwrap_or(&Value::Nil)).unwrap_or_default();
            let to = local_name(get(d, "to").unwrap_or(&Value::Nil)).unwrap_or_default();
            let violating = flag(d, "violating");
            PopupRow {
                text: format!("{from} -> {to}"),
                violating,
                color: if violating {
                    Role::Violation
                } else {
                    Role::Ink
                },
            }
        })
        .collect();
    rows.sort_by(|a, b| b.violating.cmp(&a.violating).then(a.text.cmp(&b.text)));
    rows
}
