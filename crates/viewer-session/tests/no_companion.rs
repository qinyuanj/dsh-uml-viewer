use std::collections::{BTreeMap, BTreeSet};

fn dev_only(name: &str) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(format!(
        "{}/../../crates/{name}/Cargo.toml",
        env!("CARGO_MANIFEST_DIR")
    )) else {
        return BTreeSet::new();
    };
    let (mut shipped, mut dev, mut sec) = (BTreeSet::new(), BTreeSet::new(), "");
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sec = s;
        } else if !line.is_empty()
            && !line.starts_with('#')
            && let Some((k, _)) = line.split_once('=')
        {
            let k = k.trim().to_owned();
            if sec == "dev-dependencies" {
                dev.insert(k);
            } else if sec == "dependencies" || sec == "build-dependencies" {
                shipped.insert(k);
            }
        }
    }
    dev.difference(&shipped).cloned().collect()
}

#[test]
fn viewer_session_links_no_companion_or_gui_stack() {
    let text =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
    let mut graph: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for block in text.split("[[package]]").skip(1) {
        let (mut name, mut in_deps, mut deps) = (None, false, Vec::new());
        for line in block.lines().map(str::trim) {
            if let Some(n) = line.strip_prefix("name = ") {
                name = Some(n.trim_matches('"').to_owned());
            } else if line.starts_with("dependencies = [") {
                in_deps = true;
            } else if in_deps && line == "]" {
                in_deps = false;
            } else if in_deps {
                deps.push(
                    line.trim_end_matches(',')
                        .trim_matches('"')
                        .split(' ')
                        .next()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
        if let Some(name) = name {
            let skip = dev_only(&name);
            graph
                .entry(name)
                .or_default()
                .extend(deps.into_iter().filter(|d| !skip.contains(d)));
        }
    }
    assert!(!graph.contains_key("companion") && !graph.contains_key("viewer"));
    let (mut seen, mut todo) = (BTreeSet::new(), vec!["viewer-session".to_owned()]);
    while let Some(name) = todo.pop() {
        if seen.insert(name.clone()) {
            todo.extend(graph.get(&name).cloned().unwrap_or_default());
        }
    }
    let banned: Vec<_> = seen
        .iter()
        .filter(|n| {
            matches!(n.as_str(), "companion" | "viewer" | "platform")
                || n.starts_with("egui")
                || n.starts_with("eframe")
                || n.starts_with("winit")
                || n.starts_with("wgpu")
        })
        .collect();
    assert!(banned.is_empty(), "{banned:?}");
}
