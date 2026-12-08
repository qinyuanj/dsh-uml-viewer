use std::collections::HashSet;

use edn::Value;
use edn::record::{get, local_name, seq};
use serde_json::{Value as Json, json};

use crate::commands::{self, PopupRow};
use crate::frame::role_json;

pub const MAX_ITEMS: usize = 1024;
pub const MAX_VIA_IDS: usize = 256;
pub const MAX_ROWS_PER_ITEM: usize = 128;
pub const MAX_ROWS: usize = 2048;
pub const MAX_TEXT_BYTES: usize = 4096;
pub const MAX_METADATA_BYTES: usize = 512 * 1024;

pub fn metadata(scene: &Value) -> Json {
    match build(scene) {
        Some((edges, indicators)) => {
            let value = json!({"complete": true, "edges": edges, "indicators": indicators});
            if compact_len(&value) <= MAX_METADATA_BYTES {
                value
            } else {
                incomplete()
            }
        }
        None => incomplete(),
    }
}

fn incomplete() -> Json {
    json!({"complete": false, "edges": [], "indicators": []})
}

fn compact_len(value: &Json) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

fn edn_text(id: &Value) -> Option<String> {
    let text = edn::encode(id).ok()?;
    (text.len() <= MAX_TEXT_BYTES).then_some(text)
}

fn rows(deps: &[Value]) -> Option<Vec<PopupRow>> {
    if deps.len() > MAX_ROWS_PER_ITEM {
        return None;
    }
    for dep in deps {
        let from = get(dep, "from").and_then(local_name).unwrap_or_default();
        let to = get(dep, "to").and_then(local_name).unwrap_or_default();
        if from.len().saturating_add(to.len()).saturating_add(4) > MAX_TEXT_BYTES {
            return None;
        }
    }
    Some(commands::dependency_rows(deps))
}

fn rows_json(rows: &[PopupRow]) -> Json {
    Json::Array(
        rows.iter()
            .map(|r| json!({"text": r.text, "violating": r.violating, "ink": role_json(r.color)}))
            .collect(),
    )
}

fn build(scene: &Value) -> Option<(Vec<Json>, Vec<Json>)> {
    let edges = seq(get(scene, "edges"));
    let indicators = seq(get(scene, "dep-indicators"));
    if edges.len() + indicators.len() > MAX_ITEMS {
        return None;
    }
    let (mut total_rows, mut bytes) = (0usize, 0usize);
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut edge_entries = Vec::new();
    for edge in edges {
        let from = get(edge, "from").and_then(edn_text)?;
        let to = get(edge, "to").and_then(edn_text)?;
        if !seen.insert((from.clone(), to.clone())) {
            continue;
        }
        if seq(get(edge, "via-ids")).len() > MAX_VIA_IDS
            || seq(get(edge, "deps")).len() > MAX_ROWS_PER_ITEM
        {
            return None;
        }
        let via: Vec<String> = match get(edge, "via-ids") {
            Some(Value::Vector(ids)) => ids.iter().map(edn_text).collect::<Option<_>>()?,
            _ => Vec::new(),
        };
        let raw_deps = scene::hit::deps_of(edge);
        let deps = rows(seq(raw_deps.as_ref()))?;
        total_rows += deps.len();
        if deps.len() > MAX_ROWS_PER_ITEM || total_rows > MAX_ROWS {
            return None;
        }
        let entry = json!({"from": from, "to": to, "viaIds": via, "rows": rows_json(&deps)});
        bytes = bytes.saturating_add(compact_len(&entry));
        if bytes > MAX_METADATA_BYTES {
            return None;
        }
        edge_entries.push(entry);
    }
    let mut indicator_entries = Vec::new();
    for indicator in indicators {
        let id = get(indicator, "id").and_then(edn_text)?;
        let triangle: Vec<[f64; 2]> = seq(get(indicator, "triangle"))
            .iter()
            .filter_map(scene::vec2)
            .collect();
        if triangle.len() != 3 {
            continue;
        }
        let deps = rows(seq(get(indicator, "deps")))?;
        total_rows += deps.len();
        if deps.len() > MAX_ROWS_PER_ITEM || total_rows > MAX_ROWS {
            return None;
        }
        let entry = json!({"id": id, "points": triangle, "rows": rows_json(&deps)});
        bytes = bytes.saturating_add(compact_len(&entry));
        if bytes > MAX_METADATA_BYTES {
            return None;
        }
        indicator_entries.push(entry);
    }
    if edge_entries
        .iter()
        .chain(indicator_entries.iter())
        .any(has_oversized_string)
    {
        return None;
    }
    Some((edge_entries, indicator_entries))
}

fn has_oversized_string(value: &Json) -> bool {
    match value {
        Json::String(text) => text.len() > MAX_TEXT_BYTES,
        Json::Array(items) => items.iter().any(has_oversized_string),
        Json::Object(map) => map
            .iter()
            .any(|(k, v)| k.len() > MAX_TEXT_BYTES || has_oversized_string(v)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(from: &str, to: &str, violating: bool) -> Value {
        Value::Map(vec![
            (Value::keyword("from"), Value::keyword(from)),
            (Value::keyword("to"), Value::keyword(to)),
            (Value::keyword("violating"), Value::Bool(violating)),
        ])
    }

    fn edge(from: &str, to: &str, extra: Vec<(&str, Value)>) -> Value {
        let mut entries = vec![
            (Value::keyword("from"), Value::keyword(from)),
            (Value::keyword("to"), Value::keyword(to)),
        ];
        entries.extend(extra.into_iter().map(|(k, v)| (Value::keyword(k), v)));
        Value::Map(entries)
    }

    fn scene(edges: Vec<Value>, indicators: Vec<Value>) -> Value {
        Value::Map(vec![
            (Value::keyword("edges"), Value::Vector(edges)),
            (Value::keyword("dep-indicators"), Value::Vector(indicators)),
        ])
    }

    #[test]
    fn bundled_edges_dedup_indicators_and_empty_scene() {
        assert_eq!(
            metadata(&Value::Map(vec![])),
            json!({"complete": true, "edges": [], "indicators": []})
        );
        let bundled = edge(
            "api",
            "serde",
            vec![
                (
                    "via-ids",
                    Value::Vector(vec![
                        Value::keyword("core.order"),
                        Value::keyword("core.price"),
                    ]),
                ),
                (
                    "deps",
                    Value::Vector(vec![
                        dep("api", "core.order", false),
                        dep("core.order", "serde", true),
                    ]),
                ),
            ],
        );
        let plain = edge("api", "store", vec![]);
        let indicator = Value::Map(vec![
            (Value::keyword("id"), Value::keyword("core")),
            (
                Value::keyword("triangle"),
                edn::parse("[[10 20] [16.5 24] [10 28.5]]").unwrap(),
            ),
            (
                Value::keyword("deps"),
                Value::Vector(vec![dep("core", "util", true)]),
            ),
        ]);
        let out = metadata(&scene(vec![bundled, plain.clone(), plain], vec![indicator]));
        assert_eq!(out["complete"], json!(true));
        assert_eq!(out["edges"].as_array().unwrap().len(), 2);
        assert_eq!(
            out["edges"][0]["viaIds"],
            json!([":core.order", ":core.price"])
        );
        assert_eq!(out["edges"][0]["rows"][0]["violating"], json!(true));
        assert_eq!(out["edges"][1]["rows"][0]["text"], json!("api -> store"));
        assert_eq!(
            out["indicators"][0]["points"],
            json!([[10.0, 20.0], [16.5, 24.0], [10.0, 28.5]])
        );
    }

    #[test]
    fn every_bound_fails_closed() {
        let too_many = (0..=MAX_ITEMS)
            .map(|n| edge(&format!("c{n}"), "b", vec![]))
            .collect();
        assert_eq!(metadata(&scene(too_many, vec![]))["complete"], json!(false));
        let long_via = edge(
            "a",
            "b",
            vec![(
                "via-ids",
                Value::Vector(
                    (0..=MAX_VIA_IDS)
                        .map(|n| Value::keyword(&format!("c{n}")))
                        .collect(),
                ),
            )],
        );
        assert_eq!(
            metadata(&scene(vec![long_via], vec![]))["complete"],
            json!(false)
        );
        let many_rows = edge(
            "a",
            "b",
            vec![(
                "deps",
                Value::Vector(
                    (0..=MAX_ROWS_PER_ITEM)
                        .map(|_| dep("a", "b", false))
                        .collect(),
                ),
            )],
        );
        assert_eq!(
            metadata(&scene(vec![many_rows], vec![]))["complete"],
            json!(false)
        );
        let long_text = "x".repeat(MAX_TEXT_BYTES + 1);
        assert_eq!(
            metadata(&scene(vec![edge(&long_text, "b", vec![])], vec![]))["complete"],
            json!(false)
        );
    }
}
