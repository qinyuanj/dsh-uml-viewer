use edn::Value;
use scene::document::ViewState;
use scene::{GRADE_WORST, Rect};
use serde_json::{Map, Value as Json, json};

use crate::commands;
use crate::lod::{self, Tier};
use crate::strings::Lang;
use crate::theme::{self, Role, RowMarker};

pub const SCHEMA: &str = "dsh-uml-viewer/scene-frame";
pub const VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: f64,
    pub height: f64,
    pub camera_x: f64,
    pub camera_y: f64,
    pub zoom: f64,
    pub tier: Tier,
    pub waiting: bool,
    pub world: Vec<Json>,
    pub edges: Vec<Json>,
    pub chrome: Vec<Json>,
    pub legend: Json,
    pub dry: Option<Json>,
}

fn dry_number(value: Option<&edn::Value>) -> Option<f64> {
    value.and_then(edn::record::num)
}

fn dry_text(value: Option<&edn::Value>) -> Option<String> {
    value.and_then(edn::record::text).map(str::to_owned)
}

fn dry_cluster(value: &edn::Value) -> Json {
    let members = edn::record::seq(edn::record::get(value, "members"))
        .iter()
        .map(|member| {
            json!({
                "file": dry_text(edn::record::get(member, "file")).unwrap_or_default(),
                "startLine": dry_number(edn::record::get(member, "start-line")).unwrap_or(0.0) as i64,
                "endLine": dry_number(edn::record::get(member, "end-line")).unwrap_or(0.0) as i64,
                "name": dry_text(edn::record::get(member, "name")),
                "class": edn::record::get(member, "class").and_then(|id| edn::encode(id).ok()).filter(|id| id != "nil"),
            })
        })
        .collect::<Vec<_>>();
    let classes = edn::record::seq(edn::record::get(value, "classes"))
        .iter()
        .filter_map(|class| edn::encode(class).ok().filter(|id| id != "nil"))
        .collect::<Vec<_>>();
    json!({
        "members": members,
        "classes": classes,
        "weakest": dry_number(edn::record::get(value, "weakest")).unwrap_or(0.0),
    })
}

fn dry_json(value: &edn::Value) -> Json {
    let clusters = edn::record::seq(edn::record::get(value, "cluster-list"))
        .iter()
        .map(dry_cluster)
        .collect::<Vec<_>>();
    json!({
        "candidates": dry_number(edn::record::get(value, "candidates")).unwrap_or(0.0) as i64,
        "attributed": dry_number(edn::record::get(value, "attributed")).unwrap_or(0.0) as i64,
        "unattributed": dry_number(edn::record::get(value, "unattributed")).unwrap_or(0.0) as i64,
        "clusters": dry_number(edn::record::get(value, "clusters")).unwrap_or(0.0) as i64,
        "shownClusters": clusters.len(),
        "truncated": edn::record::get(value, "truncated") == Some(&edn::Value::Bool(true)),
        "weakest": dry_number(edn::record::get(value, "weakest")),
        "clusterList": clusters,
    })
}

fn legend_json(lang: Lang) -> Json {
    let t = &lang.text().legend;
    let box_row = |id, label, shape, fill, stroke| json!({"id": id, "label": label, "sample": {"kind": "box", "shape": shape, "fill": role_json(fill), "stroke": role_json(stroke), "dimmed": false}});
    let line_row = |id, label, stroke, dimmed| json!({"id": id, "label": label, "sample": {"kind": "line", "stroke": role_json(stroke), "dimmed": dimmed}});
    json!({
        "sections": [
            {
                "id": "shapes",
                "title": t.shapes,
                "rows": [
                    box_row("class-box", t.class_box, "rect", Role::QualityFill(Some(3.0)), Role::QualityStroke(Some(3.0))),
                    box_row("component-box", t.component_box, "rect", Role::PackageFill(Some(7.0)), Role::PackageStroke(Some(7.0))),
                    box_row("foreign-package", t.foreign_package, "oval", Role::QualityFill(Some(GRADE_WORST)), Role::QualityStroke(Some(GRADE_WORST))),
                ],
            },
            {
                "id": "quality",
                "title": t.quality,
                "rows": [
                    {"id": "quality-ramp", "label": t.quality_ramp, "sample": {"kind": "ramp", "stops": [role_json(Role::QualityFill(Some(0.0))), role_json(Role::QualityFill(Some(5.0))), role_json(Role::QualityFill(Some(10.0)))]}},
                    {"id": "no-data", "label": t.no_data, "sample": {"kind": "dot", "fill": role_json(Role::NoData)}},
                    box_row("selected", t.selected, "rect", Role::QualityFill(Some(3.0)), Role::Selected),
                ],
            },
            {
                "id": "relations",
                "title": t.relations,
                "rows": [
                    line_row("relation", t.relation, Role::Relation, false),
                    line_row("violation", t.violation, Role::Violation, false),
                    line_row("relation-hover", t.relation_hover, Role::RelationHover, false),
                    line_row("dependency-chain", t.dependency_chain, Role::DependencyChain, false),
                    line_row("dimmed", t.dimmed, Role::Relation, true),
                ],
            },
        ],
    })
}

pub fn paint_zoom(state: &ViewState) -> f64 {
    if state.zoom > 0.0 { state.zoom } else { 1.0 }
}

pub fn build(state: &ViewState, width: f64, height: f64, lang: Lang) -> Frame {
    let zoom = paint_zoom(state);
    let (world, edges) = if state.waiting {
        (Vec::new(), Vec::new())
    } else {
        (
            commands::world(
                &state.scene,
                state.selected.as_ref(),
                state.hover.as_ref(),
                lang,
            ),
            commands::edges(&state.scene, state.selected.as_ref(), state.hover.as_ref()),
        )
    };
    Frame {
        width,
        height,
        camera_x: state.cam_x,
        camera_y: state.cam_y,
        zoom,
        tier: lod::tier(zoom),
        waiting: state.waiting,
        world,
        edges,
        chrome: commands::popup(state, width, height).into_iter().collect(),
        legend: legend_json(lang),
        dry: state
            .document
            .as_ref()
            .and_then(|doc| scene::dry::document_summary(doc, &state.snapshots))
            .map(|summary| dry_json(&summary))
            .filter(|json| json != &Json::Null),
    }
}

impl Frame {
    pub fn to_json(&self) -> Json {
        let mut json = json!({
            "schema": SCHEMA,
            "version": VERSION,
            "viewport": {"width": self.width, "height": self.height},
            "camera": {"x": self.camera_x, "y": self.camera_y, "zoom": self.zoom},
            "lod": tier_name(self.tier),
            "waiting": self.waiting,
            "style": style(),
            "world": self.world,
            "edges": self.edges,
            "chrome": self.chrome,
            "legend": self.legend,
        });
        if let Some(dry) = &self.dry
            && let Some(object) = json.as_object_mut()
        {
            object.insert("dry".into(), dry.clone());
        }
        json
    }

    pub fn to_json_with_hover(&self, scene: &Value) -> Json {
        let mut json = self.to_json();
        if let Some(object) = json.as_object_mut() {
            object.insert("hover".into(), crate::hover::metadata(scene));
        }
        json
    }

    pub fn to_json_string_with_hover(&self, scene: &Value) -> String {
        let mut text =
            serde_json::to_string_pretty(&self.to_json_with_hover(scene)).expect("frame JSON");
        text.push('\n');
        text
    }

    pub fn to_json_string(&self) -> String {
        let mut text = serde_json::to_string_pretty(&self.to_json()).expect("frame JSON");
        text.push('\n');
        text
    }
}

pub fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Blocks => "blocks",
        Tier::Frames => "frames",
        Tier::Full => "full",
    }
}

pub(crate) fn f32n(x: f32) -> Json {
    let value: f64 = x.to_string().parse().unwrap_or(x as f64);
    json!(value)
}

fn style() -> Json {
    use theme::{fonts, radius, widths};
    json!({
        "fonts": {
            "canvas": f32n(fonts::CANVAS),
            "level": f32n(fonts::LEVEL),
            "marker": f32n(fonts::MARKER),
            "badge": f32n(fonts::BADGE),
            "port": f32n(fonts::PORT),
            "chrome": f32n(fonts::CHROME),
        },
        "widths": {
            "band": f32n(widths::BAND),
            "rule": f32n(widths::RULE),
            "dot": f32n(widths::DOT),
            "dash": f32n(widths::DASH),
            "dashGap": f32n(widths::DASH_GAP),
            "portLink": f32n(widths::PORT_LINK),
        },
        "radius": {
            "class": f32n(radius::CLASS),
            "package": f32n(radius::PACKAGE),
            "port": f32n(radius::PORT),
            "rowWash": f32n(radius::ROW_WASH),
        },
        "dimAlpha": theme::ALPHA_DIMMED,
        "lodZoom": {"frames": lod::FRAMES_ZOOM, "full": lod::FULL_ZOOM},
        "minTextPx": lod::MIN_TEXT_PX,
        "edgeDecimatePx": lod::DECIMATE_PX,
    })
}

pub fn role_json(role: Role) -> Json {
    let mut map = Map::new();
    map.insert("role".into(), json!(role.name()));
    match role {
        Role::QualityFill(g)
        | Role::QualityStroke(g)
        | Role::PackageFill(g)
        | Role::PackageStroke(g) => {
            map.insert("grade".into(), json!(g));
        }
        Role::Coverage(p) => {
            map.insert("ratio".into(), json!(p));
        }
        _ => {}
    }
    Json::Object(map)
}

pub(crate) fn id_json(id: Option<&Value>) -> Json {
    id.map_or(Json::Null, |v| json!(edn::encode(v).unwrap_or_default()))
}

pub(crate) fn rect_json(r: &Rect) -> Json {
    json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h})
}

pub(crate) fn point(p: &[f64; 2]) -> Json {
    json!([p[0], p[1]])
}

pub(crate) fn marker_json(m: &RowMarker) -> Json {
    json!({"wash": role_json(m.wash), "bar": role_json(m.bar), "barWidth": f32n(m.bar_width)})
}
