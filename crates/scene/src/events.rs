//! Pure application transitions: navigation, camera fit, selection, breadcrumbs and locate.

use crate::document::{self, ViewState};
use crate::geom::{self, Rect};
use crate::hierarchy as H;
use crate::hit;
use edn::Value;
use edn::record::{drop_keys, flag, get, local_name, name, num, seq};
use std::collections::{HashMap, HashSet};

/// Canvas geometry for camera math: window size and optional usable view width.
#[derive(Debug, Clone, Default)]
pub struct Dims {
    pub window_w: f64,
    pub window_h: f64,
    pub view_w: Option<f64>,
}

impl Dims {
    fn vw(&self) -> f64 {
        self.view_w.unwrap_or(if self.window_w > 0.0 {
            self.window_w
        } else {
            1500.0
        })
    }

    fn vh(&self) -> f64 {
        if self.window_h > 0.0 {
            self.window_h
        } else {
            900.0
        }
    }
}

const ZOOM_MIN: f64 = 0.1;
const ZOOM_MAX: f64 = 10.0;
/// Screen-space padding around fitted diagram content, in CSS px.
pub const FIT_PADDING_PX: f64 = 16.0;
/// Minimum readable class-name height in CSS px (`12.0`).
pub const MIN_READABLE_NAME_PX: f64 = 12.0;
/// World-space class-name font size (`frame::theme::fonts::CANVAS = 16.0`).
pub const CANVAS_FONT_PX: f64 = 16.0;
/// Minimum world-space class-name text slot emitted by `frame::commands::text_slots`
/// (classes with a level badge compress their header slot from 16.0 to 15.0).
pub const MIN_NAME_SLOT_PX: f64 = 15.0;
/// Minimum zoom for initial readable view (`12.0 / 15.0 = 0.8`), guaranteeing every
/// class name renders at `>= 12` CSS px.
pub const MIN_READABLE_ZOOM: f64 = MIN_READABLE_NAME_PX / MIN_NAME_SLOT_PX;

fn clamp_zoom(z: f64) -> f64 {
    z.clamp(ZOOM_MIN, ZOOM_MAX)
}

fn zoom_of(s: &ViewState) -> f64 {
    if s.zoom == 0.0 { 1.0 } else { s.zoom }
}

fn rebuild(mut s: ViewState) -> ViewState {
    if let Some(doc) = s.document.clone()
        && flag(&doc, "hierarchical")
    {
        s.scene = document::compile_view(&doc, &s.snapshots, &s.focus.clone(), &s.extra.clone());
        s = document::drop_missing_detail(s);
    }
    s
}

fn navigate(s: ViewState) -> ViewState {
    let mut s = rebuild(s);
    s.cam_x = 0.0;
    s.cam_y = 0.0;
    s.selected = None;
    s.hover = None;
    s.pointer = None;
    s.fit_pending = true;
    s
}

/// Switch to a named proposal, or back to the source tree with `None`.
pub fn show_proposal(s: &ViewState, id: Option<&Value>) -> ViewState {
    if let Some(id) = id
        && !matches!(id, Value::Nil)
        && let Some(doc) = &s.document
        && !H::named_proposals(doc)
            .iter()
            .any(|p| get(p, "id") == Some(id))
    {
        return s.clone();
    }
    let mut n = s.clone();
    n.focus = vec![];
    n.extra = match &id {
        Some(id) => {
            let mut extra = n.extra.clone();
            extra.assoc(Value::keyword("proposal-id"), (*id).clone());
            extra
        }
        None => drop_keys(&n.extra, &["proposal-id"]),
    };
    n.extra
        .assoc(Value::keyword("proposal"), Value::Bool(id.is_some()));
    n.extra = drop_keys(&n.extra, &["open-layer"]);
    navigate(n)
}

pub fn cycle_declutter(s: &ViewState) -> ViewState {
    let mut n = s.clone();
    let next = H::next_declutter(get(&s.extra, "declutter"));
    n.extra.assoc(Value::keyword("declutter"), next);
    rebuild(n)
}

pub fn declutter_modes() -> Vec<Value> {
    H::declutter_modes()
}

pub fn set_declutter(s: &ViewState, mode: &Value) -> ViewState {
    if !H::declutter_modes().iter().any(|known| known == mode) {
        return s.clone();
    }
    let mut n = s.clone();
    n.extra.assoc(Value::keyword("declutter"), mode.clone());
    rebuild(n)
}

/// Enter a namespace, a proposal package or a nested proposal group.
pub fn drill(s: &ViewState, id: &Value) -> ViewState {
    let mut n = s.clone();
    n.focus = vec![];
    let proposals = s
        .document
        .as_ref()
        .map(H::named_proposals)
        .unwrap_or_default();
    let pid = document::active_proposal_id(&proposals, &s.extra);
    if pid.is_some()
        && (H::proposal_package_id(Some(id))
            || s.document
                .as_ref()
                .is_some_and(|d| H::find_nested_group(d, pid.as_ref(), id).is_some()))
    {
        n.extra.assoc(Value::keyword("open-layer"), id.clone());
    } else {
        n.focus = s.focus.clone();
        let last = name(id);
        n.focus
            .push(Value::keyword(last.rsplit('.').next().unwrap_or("")));
    }
    navigate(n)
}

/// Leave one level: close the open proposal layer, else shorten the focus.
pub fn back(s: &ViewState) -> ViewState {
    let layer = get(&s.extra, "open-layer").filter(|l| !matches!(l, Value::Nil));
    if layer.is_none() && s.focus.is_empty() {
        return s.clone();
    }
    let mut n = s.clone();
    if layer.is_some() {
        n.extra = drop_keys(&n.extra, &["open-layer"]);
    } else {
        n.focus = s.focus[..s.focus.len() - 1].to_vec();
    }
    navigate(n)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Crumb {
    pub id: Option<Value>,
    pub name: String,
    pub view: CrumbView,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CrumbView {
    Source { depth: usize },
    Proposal { layer: Option<Value> },
}

pub fn breadcrumbs(s: &ViewState) -> Vec<Crumb> {
    let Some(doc) = &s.document else {
        return Vec::new();
    };
    let root = Crumb {
        id: None,
        name: document_title(doc),
        view: CrumbView::Source { depth: 0 },
    };
    if !flag(doc, "hierarchical") {
        return vec![root];
    }
    let proposals = H::named_proposals(doc);
    let pid = document::active_proposal_id(&proposals, &s.extra);
    let layer = get(&s.extra, "open-layer")
        .filter(|l| !matches!(l, Value::Nil))
        .cloned();
    if let Some(pid) = pid.filter(|_| s.focus.is_empty()) {
        if let Some(layer) = layer {
            return proposal_path(s, doc, &proposals, &pid, &layer);
        }
        if !proposals.is_empty() {
            return vec![proposal_level(&proposals, &pid)];
        }
    }
    let mut out = vec![root];
    let mut path = String::new();
    for (i, segment) in s.focus.iter().enumerate() {
        let segment = name(segment);
        if path.is_empty() {
            path.clone_from(&segment);
        } else {
            path.push('.');
            path.push_str(&segment);
        }
        out.push(Crumb {
            id: Some(Value::keyword(&path)),
            name: segment,
            view: CrumbView::Source { depth: i + 1 },
        });
    }
    out
}

pub fn back_to(s: &ViewState, target: Option<&Value>) -> Option<ViewState> {
    let crumbs = breadcrumbs(s);
    let index = crumbs
        .iter()
        .position(|crumb| crumb.id.as_ref() == target)?;
    if index + 1 == crumbs.len() {
        return Some(s.clone());
    }
    let mut n = s.clone();
    match &crumbs[index].view {
        CrumbView::Source { depth } => {
            n.focus = s.focus[..(*depth).min(s.focus.len())].to_vec();
            n.extra = drop_keys(&n.extra, &["open-layer"]);
        }
        CrumbView::Proposal { layer } => {
            n.focus = Vec::new();
            n.extra = match layer {
                Some(layer) => {
                    let mut extra = n.extra.clone();
                    extra.assoc(Value::keyword("open-layer"), layer.clone());
                    extra
                }
                None => drop_keys(&n.extra, &["open-layer"]),
            };
        }
    }
    Some(navigate(n))
}

fn document_title(doc: &Value) -> String {
    match get(doc, "title") {
        Some(Value::String(title)) => title.clone(),
        Some(other) => name(other),
        None => "UML".to_owned(),
    }
}

fn proposal_level(proposals: &[Value], pid: &Value) -> Crumb {
    let named = proposals.iter().find(|p| get(p, "id") == Some(pid));
    Crumb {
        id: Some(pid.clone()),
        name: named.map_or_else(|| name(pid), proposal_name),
        view: CrumbView::Proposal { layer: None },
    }
}

fn proposal_name(proposal: &Value) -> String {
    match get(proposal, "name") {
        Some(Value::String(text)) if !text.is_empty() => text.clone(),
        Some(other) => name(other),
        None => get(proposal, "id").map_or_else(String::new, name),
    }
}

fn layer_box_id(layer: &Value) -> Value {
    Value::keyword(&format!(
        "proposal.{}",
        local_name(get(layer, "id").unwrap_or(&Value::Nil)).unwrap_or_default()
    ))
}

fn layer_crumb(layer: &Value) -> Crumb {
    let id = layer_box_id(layer);
    Crumb {
        id: Some(id.clone()),
        name: declared_name(layer),
        view: CrumbView::Proposal { layer: Some(id) },
    }
}

fn declared_name(node: &Value) -> String {
    match get(node, "label") {
        Some(Value::String(text)) if !text.is_empty() => text.clone(),
        Some(other) => name(other),
        None => local_name(get(node, "id").unwrap_or(&Value::Nil))
            .unwrap_or_default()
            .to_owned(),
    }
}

fn proposal_path(
    s: &ViewState,
    doc: &Value,
    proposals: &[Value],
    pid: &Value,
    layer: &Value,
) -> Vec<Crumb> {
    let root = proposal_level(proposals, pid);
    let Some(proposal) = H::chosen(doc, Some(pid)).0 else {
        return vec![root];
    };
    let layers = seq(get(&proposal, "layers")).to_vec();
    for declared in &layers {
        if let Some(path) = group_path(get(declared, "nses"), layer) {
            let mut out = vec![root, layer_crumb(declared)];
            for group in path {
                let id = get(&group, "id").cloned();
                out.push(Crumb {
                    id: id.clone(),
                    name: declared_name(&group),
                    view: CrumbView::Proposal { layer: id },
                });
            }
            return out;
        }
    }
    let open = local_name(layer).unwrap_or_default().to_owned();
    if let Some(declared) = layers
        .iter()
        .find(|declared| local_name(&layer_box_id(declared)) == Some(open.as_str()))
    {
        return vec![root, layer_crumb(declared)];
    }
    match seq(get(&s.scene, "packages"))
        .iter()
        .find(|p| get(p, "id") == Some(layer))
        .and_then(|p| match get(p, "label") {
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        }) {
        Some(name) => vec![
            root,
            Crumb {
                id: Some(layer.clone()),
                name,
                view: CrumbView::Proposal {
                    layer: Some(layer.clone()),
                },
            },
        ],
        None => vec![root],
    }
}

fn group_path(nses: Option<&Value>, target: &Value) -> Option<Vec<Value>> {
    for node in seq(nses) {
        if !matches!(node, Value::Map(_)) {
            continue;
        }
        if get(node, "id").and_then(local_name) == local_name(target) {
            return Some(vec![node.clone()]);
        }
        if let Some(mut below) = group_path(get(node, "nses"), target) {
            below.insert(0, node.clone());
            return Some(below);
        }
    }
    None
}

fn include_rect(bounds: &mut Option<[f64; 4]>, r: Rect) {
    match bounds {
        Some([x0, y0, x1, y1]) => {
            *x0 = x0.min(r.x);
            *y0 = y0.min(r.y);
            *x1 = x1.max(r.right());
            *y1 = y1.max(r.bottom());
        }
        None => *bounds = Some([r.x, r.y, r.right(), r.bottom()]),
    }
}

fn include_point(bounds: &mut Option<[f64; 4]>, [x, y]: [f64; 2]) {
    match bounds {
        Some([x0, y0, x1, y1]) => {
            *x0 = x0.min(x);
            *y0 = y0.min(y);
            *x1 = x1.max(x);
            *y1 = y1.max(y);
        }
        None => *bounds = Some([x, y, x, y]),
    }
}

/// Tight world-space bounding box of drawn scene elements, falling back to
/// `:size` when the scene has no elements (e.g. empty or waiting).
pub fn scene_content_bounds(scene: &Value) -> Rect {
    let mut bounds: Option<[f64; 4]> = None;
    for c in seq(get(scene, "classes")) {
        if let Some(r) = get(c, "rect").and_then(Rect::from_value) {
            include_rect(&mut bounds, r);
        }
        for key in ["in-ports", "out-ports"] {
            for p in seq(get(c, key)) {
                if let Some(r) = get(p, "rect").and_then(Rect::from_value) {
                    include_rect(&mut bounds, r);
                }
            }
        }
    }
    for p in seq(get(scene, "packages")) {
        if let Some(r) = get(p, "rect").and_then(Rect::from_value) {
            include_rect(&mut bounds, r);
        }
    }
    for lb in seq(get(scene, "layer-bands")) {
        if let Some(r) = get(lb, "bounds").and_then(Rect::from_value) {
            include_rect(&mut bounds, r);
        }
    }
    let hide_edges = get(scene, "diagram").is_some_and(|d| flag(d, "hide-edges"));
    if hide_edges {
        for ind in seq(get(scene, "dep-indicators")) {
            for pt in seq(get(ind, "triangle")) {
                if let Some(p) = geom::vec2(pt) {
                    include_point(&mut bounds, p);
                }
            }
        }
    } else {
        for e in seq(get(scene, "edges")) {
            if let Some(bb) = get(e, "draw-bounds").and_then(Rect::from_value) {
                include_rect(&mut bounds, bb);
            } else {
                let strokes = seq(get(e, "strokes"));
                if !strokes.is_empty() {
                    for stroke in strokes {
                        for pt in seq(Some(stroke)) {
                            if let Some(p) = geom::vec2(pt) {
                                include_point(&mut bounds, p);
                            }
                        }
                    }
                } else {
                    for pt in seq(get(e, "points")) {
                        if let Some(p) = geom::vec2(pt) {
                            include_point(&mut bounds, p);
                        }
                    }
                }
            }
            for key in ["tip", "behind"] {
                if let Some(p) = get(e, key).and_then(geom::vec2) {
                    include_point(&mut bounds, p);
                }
            }
        }
    }
    if let Some([x0, y0, x1, y1]) = bounds {
        return Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0));
    }
    let size = get(scene, "size");
    let field = |k: &str, d: f64| size.and_then(|s| get(s, k)).and_then(num).unwrap_or(d);
    let (x0, y0) = (field("min-x", 0.0), field("min-y", 0.0));
    let w = (field("w", 800.0) - x0).max(1.0);
    let h = (field("h", 600.0) - y0).max(1.0);
    Rect::new(x0, y0, w, h)
}

fn package_by_id<'a>(scene: &'a Value, id: &Value) -> Option<&'a Value> {
    seq(get(scene, "packages"))
        .iter()
        .find(|p| get(p, "id") == Some(id))
}

fn selected_rect(scene: &Value, selected: &Value) -> Option<Rect> {
    let class_rect = |id: &Value| {
        hit::class_by_id(scene, id)
            .and_then(|c| get(c, "rect"))
            .and_then(Rect::from_value)
    };
    let package_rect = |id: &Value| {
        package_by_id(scene, id)
            .and_then(|p| get(p, "rect"))
            .and_then(Rect::from_value)
    };
    match get(selected, "kind").map(name).as_deref() {
        Some("class" | "dep") => get(selected, "id").and_then(class_rect),
        Some("package") => get(selected, "id").and_then(package_rect),
        Some("port") => {
            let parent = get(selected, "parent").and_then(|pid| hit::class_by_id(scene, pid));
            let port_rect = parent.and_then(|c| {
                let id = get(selected, "id")?;
                let dir = get(selected, "dir").map(name);
                let keys: &[&str] = match dir.as_deref() {
                    Some("in") => &["in-ports"],
                    Some("out") => &["out-ports"],
                    _ => &["in-ports", "out-ports"],
                };
                keys.iter().find_map(|k| {
                    seq(get(c, k))
                        .iter()
                        .find(|p| get(p, "id") == Some(id))
                        .and_then(|p| get(p, "rect"))
                        .and_then(Rect::from_value)
                })
            });
            port_rect.or_else(|| {
                parent
                    .and_then(|c| get(c, "rect"))
                    .and_then(Rect::from_value)
            })
        }
        Some("child") => get(selected, "parent").and_then(class_rect),
        Some(_) => get(selected, "id").and_then(|id| class_rect(id).or_else(|| package_rect(id))),
        None => class_rect(selected).or_else(|| package_rect(selected)),
    }
}

fn leftmost_topmost(a: &Rect, b: &Rect) -> std::cmp::Ordering {
    a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y))
}

fn root_entry_rect(scene: &Value) -> Option<Rect> {
    let all_classes = seq(get(scene, "classes"));
    let has_real = all_classes.iter().any(|c| !flag(c, "dummy?"));
    let classes: Vec<(String, Rect)> = all_classes
        .iter()
        .filter(|c| !has_real || !flag(c, "dummy?"))
        .filter_map(|c| {
            let id = edn::encode(get(c, "id")?).ok()?;
            let rect = get(c, "rect").and_then(Rect::from_value)?;
            Some((id, rect))
        })
        .collect();
    if !classes.is_empty() {
        let class_ids: HashSet<&str> = classes.iter().map(|(id, _)| id.as_str()).collect();
        let mut seen_edges: HashSet<(String, String)> = HashSet::new();
        let mut in_degree: HashMap<String, usize> = HashMap::new();
        let mut out_degree: HashMap<String, usize> = HashMap::new();
        for e in seq(get(scene, "edges")) {
            if let (Some(from_v), Some(to_v)) = (get(e, "from"), get(e, "to"))
                && let (Ok(from), Ok(to)) = (edn::encode(from_v), edn::encode(to_v))
                && from != to
                && class_ids.contains(from.as_str())
                && class_ids.contains(to.as_str())
                && seen_edges.insert((from.clone(), to.clone()))
            {
                *out_degree.entry(from).or_default() += 1;
                *in_degree.entry(to).or_default() += 1;
            }
        }
        let zero_in = classes
            .iter()
            .filter(|(id, _)| {
                in_degree.get(id).copied().unwrap_or(0) == 0
                    && out_degree.get(id).copied().unwrap_or(0) > 0
            })
            .min_by(|(id_a, ra), (id_b, rb)| {
                let out_a = out_degree.get(id_a).copied().unwrap_or(0);
                let out_b = out_degree.get(id_b).copied().unwrap_or(0);
                out_b
                    .cmp(&out_a)
                    .then_with(|| leftmost_topmost(ra, rb))
                    .then_with(|| id_a.cmp(id_b))
            });
        if let Some((_, rect)) = zero_in {
            return Some(*rect);
        }
        return classes
            .iter()
            .min_by(|(id_a, ra), (id_b, rb)| leftmost_topmost(ra, rb).then_with(|| id_a.cmp(id_b)))
            .map(|(_, r)| *r);
    }
    seq(get(scene, "packages"))
        .iter()
        .filter_map(|p| get(p, "rect").and_then(Rect::from_value))
        .min_by(leftmost_topmost)
}

fn initial_anchor(s: &ViewState, bounds: Rect) -> Rect {
    if let Some(r) = s
        .selected
        .as_ref()
        .and_then(|sel| selected_rect(&s.scene, sel))
    {
        return r;
    }
    if let Some(r) = root_entry_rect(&s.scene) {
        return r;
    }
    bounds
}

/// Fit the whole scene into the canvas with 16 CSS px padding, centred; small
/// diagrams stay at 100%. No readable-zoom floor is applied.
pub fn fit(s: &ViewState, dims: &Dims) -> ViewState {
    let mut n = s.clone();
    n.fit_pending = false;
    let b = scene_content_bounds(&s.scene);
    let (vw, vh) = (dims.vw().max(1.0), dims.vh().max(1.0));
    let avail_w = (vw - 2.0 * FIT_PADDING_PX).max(1.0);
    let avail_h = (vh - 2.0 * FIT_PADDING_PX).max(1.0);
    let w = b.w.max(1.0);
    let h = b.h.max(1.0);
    n.zoom = clamp_zoom((avail_w / w).min(avail_h / h).min(1.0));
    n.cam_x = b.x + w / 2.0 - vw / (2.0 * n.zoom);
    n.cam_y = b.y + h / 2.0 - vh / (2.0 * n.zoom);
    n
}

/// Compute the initial camera for a freshly opened or drilled-in view: enforces
/// `MIN_READABLE_ZOOM` (0.75 => 12 CSS px class name), anchors on selected ->
/// root entry node -> leftmost-topmost when overflowing, and clamps to scene
/// bounds with 16 CSS px padding.
pub fn initial_camera(s: &ViewState, dims: &Dims) -> ViewState {
    let mut n = s.clone();
    n.fit_pending = false;
    let b = scene_content_bounds(&s.scene);
    let (vw, vh) = (dims.vw().max(1.0), dims.vh().max(1.0));
    let avail_w = (vw - 2.0 * FIT_PADDING_PX).max(1.0);
    let avail_h = (vh - 2.0 * FIT_PADDING_PX).max(1.0);
    let w = b.w.max(1.0);
    let h = b.h.max(1.0);
    let fit_zoom = clamp_zoom((avail_w / w).min(avail_h / h).min(1.0));
    let zoom = clamp_zoom(fit_zoom.clamp(MIN_READABLE_ZOOM, 1.0));
    n.zoom = zoom;

    let vis_w = vw / zoom;
    let vis_h = vh / zoom;
    if zoom <= fit_zoom + 1e-12 {
        n.cam_x = b.x + w / 2.0 - vis_w / 2.0;
        n.cam_y = b.y + h / 2.0 - vis_h / 2.0;
        return n;
    }

    let anchor = initial_anchor(s, b);
    let pad_world = FIT_PADDING_PX / zoom;
    let min_x = b.x - pad_world;
    let hi_x = b.x + w + pad_world - vis_w;
    let min_y = b.y - pad_world;
    let hi_y = b.y + h + pad_world - vis_h;
    let target_x = (anchor.cx() - vis_w / 2.0).min(anchor.x - pad_world);
    let target_y = (anchor.cy() - vis_h / 2.0).min(anchor.y - pad_world);

    n.cam_x = if hi_x > min_x {
        target_x.clamp(min_x, hi_x)
    } else {
        b.x + w / 2.0 - vis_w / 2.0
    };
    n.cam_y = if hi_y > min_y {
        target_y.clamp(min_y, hi_y)
    } else {
        b.y + h / 2.0 - vis_h / 2.0
    };
    n
}

pub fn settle(s: &ViewState, dims: &Dims) -> ViewState {
    if s.fit_pending {
        initial_camera(s, dims)
    } else {
        s.clone()
    }
}

/// The layer a hit drills into (drillable class, child row, proposal package).
pub fn layer_id(hit_value: Option<&Value>) -> Option<Value> {
    let hit_value = hit_value?;
    match get(hit_value, "kind").map(name)?.as_str() {
        "class" if flag(hit_value, "drill?") => get(hit_value, "id").cloned(),
        "child" => get(hit_value, "parent").cloned(),
        "package" if H::proposal_package_id(get(hit_value, "id")) => get(hit_value, "id").cloned(),
        _ => None,
    }
}

fn detail_id_for(hit_value: Option<&Value>) -> Option<Value> {
    match get(hit_value?, "kind").map(name).as_deref() {
        Some("class" | "child" | "port") => get(hit_value?, "id").cloned(),
        _ => None,
    }
}

pub fn select(s: &ViewState, hit_value: Option<&Value>) -> ViewState {
    let mut n = s.clone();
    n.selected = hit_value.cloned();
    if let Some(id) = detail_id_for(hit_value)
        && s.detail_id.as_ref() != Some(&id)
    {
        n.detail_scroll = 0.0;
    }
    n
}

pub fn open_detail(s: &ViewState, hit_value: Option<&Value>) -> ViewState {
    let mut n = select(s, hit_value);
    if let Some(id) = detail_id_for(hit_value) {
        n.detail_id = Some(id);
    }
    n
}

pub fn escape(s: &ViewState) -> ViewState {
    let layer = get(&s.extra, "open-layer").is_some_and(|l| !matches!(l, Value::Nil));
    if layer || !s.focus.is_empty() {
        return back(s);
    }
    let mut n = s.clone();
    n.selected = None;
    n
}

pub fn center(s: &ViewState, id: &Value, dims: &Dims) -> ViewState {
    let Some(r) = hit::class_by_id(&s.scene, id)
        .and_then(|c| get(c, "rect"))
        .and_then(geom::Rect::from_value)
    else {
        return s.clone();
    };
    let mut n = s.clone();
    let z = zoom_of(s);
    n.cam_x = r.cx() - dims.vw() / (2.0 * z);
    n.cam_y = r.cy() - dims.vh() / (2.0 * z);
    n.fit_pending = false;
    n
}

/// Activate a search target: enter its namespace (or proposal layer), select it,
/// open its card and centre it. Unknown targets are no-ops.
pub fn locate(s: &ViewState, id: &Value, dims: &Dims) -> ViewState {
    let in_doc = |c: &Value| get(c, "id") == Some(id);
    let present = s.document.as_ref().is_some_and(|d| {
        seq(get(d, "classes")).iter().any(in_doc)
            || seq(get(d, "packages"))
                .iter()
                .any(|p| seq(get(p, "classes")).iter().any(in_doc))
    });
    let hierarchical = s.document.as_ref().is_some_and(|d| flag(d, "hierarchical"));
    if !present && !hierarchical {
        return s.clone();
    }
    if !present && hierarchical {
        let doc = s.document.as_ref().unwrap();
        let id_name = name(id);
        let parts: Vec<&str> = id_name.split('.').collect();
        if parts.len() < 2 {
            return s.clone();
        }
        let parent: Vec<Value> = parts[..parts.len() - 1]
            .iter()
            .map(|p| Value::keyword(p))
            .collect();
        let candidate = document::compile_view(doc, &s.snapshots, &parent, &Value::Map(vec![]));
        if !hit::class_by_id(&candidate, id).is_some_and(|c| flag(c, "drill?")) {
            return s.clone();
        }
    }
    let mut n = s.clone();
    n.focus = vec![];
    let compile = |n: &mut ViewState, layer: Option<Value>| -> bool {
        n.extra
            .assoc(Value::keyword("open-layer"), layer.unwrap_or(Value::Nil));
        let doc = n.document.clone().unwrap();
        n.scene = document::compile_view(&doc, &n.snapshots, &n.focus.clone(), &n.extra.clone());
        hit::class_by_id(&n.scene, id)
            .is_some_and(|c| !flag(c, "dummy?") && !flag(c, "proposal-group?"))
    };
    let found = match get(&n.extra, "proposal-id")
        .cloned()
        .filter(|p| !matches!(p, Value::Nil))
    {
        Some(pid) => {
            let mut found = compile(&mut n, None);
            if !found {
                let doc = n.document.clone().unwrap();
                'outer: for p in H::named_proposals(&doc) {
                    if get(&p, "id") != Some(&pid) {
                        continue;
                    }
                    for layer in seq(get(&p, "layers")) {
                        found = compile(&mut n, Some(layer_box_id(layer)))
                            || locate_groups(&mut n, get(layer, "nses"), &compile);
                        if found {
                            break 'outer;
                        }
                    }
                }
            }
            found
        }
        None => {
            let id_name = name(id);
            let parts: Vec<&str> = id_name.split('.').collect();
            for p in &parts[..parts.len().saturating_sub(1)] {
                n.focus.push(Value::keyword(p));
            }
            compile(&mut n, None)
        }
    };
    if !found {
        return s.clone();
    }
    n.hover = None;
    n.pointer = None;
    let hit = Value::Map(vec![
        (Value::keyword("kind"), Value::keyword("class")),
        (Value::keyword("id"), id.clone()),
    ]);
    center(&open_detail(&n, Some(&hit)), id, dims)
}

fn locate_groups(
    n: &mut ViewState,
    nses: Option<&Value>,
    compile: &dyn Fn(&mut ViewState, Option<Value>) -> bool,
) -> bool {
    for x in seq(nses) {
        if matches!(x, Value::Map(_))
            && (compile(n, get(x, "id").cloned()) || locate_groups(n, get(x, "nses"), compile))
        {
            return true;
        }
    }
    false
}

pub fn close_detail(s: &ViewState) -> ViewState {
    let mut n = s.clone();
    n.detail_id = None;
    n
}
