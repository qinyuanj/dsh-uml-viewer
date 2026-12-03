use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn frame(args: &[&str]) -> String {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let shop = fixtures().join("shop");
    let out = std::env::temp_dir().join(format!(
        "uml-frame-{}-{}-{}.json",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed),
        args.join("_")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    ));
    let mut argv: Vec<OsString> = vec![
        "--frame".into(),
        "--ir".into(),
        shop.join("shop.ir.edn").into(),
        "--metrics-root".into(),
        shop.clone().into(),
        "--output".into(),
        out.clone().into(),
    ];
    argv.extend(args.iter().map(OsString::from));
    assert_eq!(ExitCode::SUCCESS, frame::run_scene(&argv), "{args:?}");
    let text = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    text
}

fn frame_json(args: &[&str]) -> serde_json::Value {
    serde_json::from_str(&frame(args)).unwrap()
}

fn compare(file: &str, actual: &str) {
    let path = fixtures().join("frames").join(file);
    if std::env::var_os("UPDATE_FRAME_GOLDENS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("missing golden {}: {e}", path.display()))
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "{file}: frame differs from {}; rerun with UPDATE_FRAME_GOLDENS=1 and review the diff",
        path.display()
    );
}

fn golden_text(file: &str) -> String {
    std::fs::read_to_string(fixtures().join("frames").join(file))
        .unwrap()
        .replace("\r\n", "\n")
}

#[test]
fn golden_frames_and_language_fallbacks() {
    compare("root.frame.json", &frame(&["--lang", "zh"]));
    compare(
        "core-selected.frame.json",
        &frame(&[
            "--lang",
            "zh",
            "--focus",
            "[:core]",
            "--select",
            "{:kind :class :id :core.order}",
        ]),
    );
    compare(
        "root-hover-frames.frame.json",
        &frame(&[
            "--lang",
            "zh",
            "--zoom",
            "0.3",
            "--camera",
            "-200,-100",
            "--hover",
            "{:kind :class :id :core}",
            "--pointer",
            "300,240",
        ]),
    );

    let english = frame(&["--lang", "en"]);
    assert_eq!(english, frame(&["--lang", "fr"]));
    assert_eq!(english, frame(&["--lang", "ja-JP"]));
    assert_eq!(english, frame(&[]));
    assert_eq!(golden_text("root.frame.json"), frame(&["--lang", "zh-CN"]));
}

#[test]
fn declutter_triangles_block_zoom_and_selection_indicators() {
    let blocks = frame_json(&[
        "--lang",
        "zh",
        "--focus",
        "[:core]",
        "--extra",
        "{:declutter :triangles}",
        "--zoom",
        "0.12",
        "--camera",
        "0,0",
    ]);
    let world = blocks["world"].as_array().unwrap();
    let edges = blocks["edges"].as_array().unwrap();
    assert_eq!(blocks["lod"], "blocks");
    assert!(
        edges.iter().any(|e| e["kind"] == "indicator"),
        "triangles declutter emits triangle indicators"
    );
    assert!(
        !edges
            .iter()
            .any(|e| e["kind"] == "stroke" || e["kind"] == "head"),
        "triangles declutter removes full arrows"
    );
    assert!(
        world.iter().any(|w| w["kind"] == "class"),
        "block zoom still draws class boxes"
    );
    assert!(blocks["chrome"].as_array().unwrap().is_empty());

    let selected = frame_json(&[
        "--lang",
        "zh",
        "--extra",
        "{:declutter :triangles}",
        "--select",
        "{:kind :class :id :api}",
    ]);
    let sel_edges = selected["edges"].as_array().unwrap();
    assert!(sel_edges.iter().any(|e| e["kind"] == "indicator"));
    assert!(
        sel_edges
            .iter()
            .any(|e| e["kind"] == "indicator" && e["violating"] == true),
        "violating triangle indicator stays marked violating"
    );
    assert!(
        sel_edges
            .iter()
            .any(|e| e["kind"] == "indicator" && e["dimmed"] == true),
        "unrelated indicators are dimmed"
    );
}

#[test]
fn port_selection_and_proposal_views_behave_as_specified() {
    let port = frame_json(&[
        "--lang",
        "zh",
        "--focus",
        "[:core]",
        "--select",
        "{:kind :port :id :api :parent :core.order :dir :in}",
        "--zoom",
        "0.6",
        "--camera",
        "0,40",
    ]);
    let world = port["world"].as_array().unwrap();
    assert!(
        world
            .iter()
            .any(|w| w["kind"] == "port" && w["fill"]["role"] == "port-fill-marked"),
        "selected port marks itself"
    );
    assert!(port["chrome"].as_array().unwrap().is_empty());

    let proposal = frame_json(&[
        "--lang",
        "zh",
        "--extra",
        "{:proposal true :proposal-id :p-shop}",
    ]);
    assert!(
        proposal["chrome"].as_array().unwrap().is_empty(),
        "proposal view carries no canvas banner chrome"
    );
    assert!(!proposal["world"].as_array().unwrap().is_empty());

    let en_proposal = frame_json(&[
        "--lang",
        "en",
        "--extra",
        "{:proposal true :proposal-id :p-shop}",
    ]);
    assert_ne!(
        proposal["legend"], en_proposal["legend"],
        "English localization applies to non-root views"
    );
}

#[test]
fn legend_no_data_roles_and_chrome_invariants() {
    fn roles(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(role) = map.get("role").and_then(|r| r.as_str()) {
                    out.push(role.to_owned());
                }
                for (key, item) in map {
                    if key != "role" {
                        roles(item, out);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    roles(item, out);
                }
            }
            _ => {}
        }
    }

    let zh: serde_json::Value = serde_json::from_str(&golden_text("root.frame.json")).unwrap();
    let en = frame_json(&["--lang", "en"]);
    fn no_data(f: &serde_json::Value) -> Vec<&str> {
        f["world"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "no-data")
            .map(|item| item["text"].as_str().unwrap())
            .collect()
    }
    assert!(no_data(&zh).iter().all(|&t| t == "无数据"));
    assert!(no_data(&en).iter().all(|&t| t == "No data"));

    let rows = |legend: &serde_json::Value| -> Vec<(String, String, String)> {
        legend["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| {
                s["rows"].as_array().unwrap().iter().map(move |r| {
                    (
                        r["id"].as_str().unwrap().to_owned(),
                        r["label"].as_str().unwrap().to_owned(),
                        s["id"].as_str().unwrap().to_owned(),
                    )
                })
            })
            .collect()
    };
    let (zh_rows, en_rows) = (rows(&zh["legend"]), rows(&en["legend"]));
    assert_eq!(
        zh_rows.iter().map(|r| (&r.0, &r.2)).collect::<Vec<_>>(),
        en_rows.iter().map(|r| (&r.0, &r.2)).collect::<Vec<_>>()
    );
    let cjk = |text: &str| text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c));
    assert!(zh_rows.iter().all(|r| cjk(&r.1)));
    assert!(en_rows.iter().all(|r| !cjk(&r.1)));

    let mut legend_roles = Vec::new();
    let mut drawn_roles = Vec::new();
    let triangles_selected = frame_json(&[
        "--lang",
        "zh",
        "--extra",
        "{:declutter :triangles}",
        "--select",
        "{:kind :class :id :api}",
    ]);
    for doc in [
        zh,
        en,
        serde_json::from_str(&golden_text("root-hover-frames.frame.json")).unwrap(),
        serde_json::from_str(&golden_text("core-selected.frame.json")).unwrap(),
        triangles_selected,
    ] {
        roles(&doc["legend"], &mut legend_roles);
        roles(&doc["world"], &mut drawn_roles);
        roles(&doc["edges"], &mut drawn_roles);
    }
    legend_roles.sort();
    legend_roles.dedup();
    for role in &legend_roles {
        assert!(drawn_roles.contains(role), "legend role {role} never drawn");
    }

    let hovered: serde_json::Value =
        serde_json::from_str(&golden_text("root-hover-frames.frame.json")).unwrap();
    let kinds: Vec<&str> = hovered["chrome"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(vec!["popup"], kinds);
}

#[test]
fn layer_band_world_commands_lead_world_under_boxes_with_full_lod_and_muted_role() {
    let root = frame_json(&["--lang", "zh"]);
    let world = root["world"].as_array().unwrap();
    let first_box_idx = world
        .iter()
        .position(|w| matches!(w["kind"].as_str(), Some("package" | "class")))
        .expect("shop root draws boxes");
    let prefix = &world[..first_box_idx];
    assert_eq!(
        6,
        prefix.len(),
        "3 descending architectural levels emit 3 rule + 3 level pairs before first package/class"
    );

    let expected_labels = ["Util", "Api · Store", "Core"];
    let mut prev_rule_y = f64::NEG_INFINITY;
    for (i, [rule, label]) in prefix.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!("rule", rule["kind"]);
        assert_eq!("full", rule["lod"]);
        assert!(rule["owner"].is_null(), "layer-band rule is non-hittable");
        assert_eq!(false, rule["dimmed"]);
        assert_eq!("muted", rule["stroke"]["role"]);
        assert!(rule.get("band").is_none() && rule.get("grade").is_none());
        let fx = rule["from"][0].as_f64().unwrap();
        let fy = rule["from"][1].as_f64().unwrap();
        let tx = rule["to"][0].as_f64().unwrap();
        let ty = rule["to"][1].as_f64().unwrap();
        assert!(fx < tx && (fy - ty).abs() < 1e-6);
        assert!(fy > prev_rule_y);
        prev_rule_y = fy;
        assert!((rule["bounds"]["x"].as_f64().unwrap() - fx).abs() < 1e-6);
        assert!((rule["bounds"]["y"].as_f64().unwrap() - (fy - 1.0)).abs() < 1e-6);
        assert!((rule["bounds"]["w"].as_f64().unwrap() - (tx - fx)).abs() < 1e-6);
        assert!((rule["bounds"]["h"].as_f64().unwrap() - 2.0).abs() < 1e-6);

        assert_eq!("level", label["kind"]);
        assert_eq!("full", label["lod"]);
        assert!(label["owner"].is_null(), "layer-band label is non-hittable");
        assert_eq!(false, label["dimmed"]);
        assert_eq!("muted", label["ink"]["role"]);
        assert_eq!(11.0, label["size"].as_f64().unwrap());
        assert_eq!(expected_labels[i], label["text"]);
        assert!(label.get("band").is_none() && label.get("grade").is_none());
        let ax = label["at"][0].as_f64().unwrap();
        let ay = label["at"][1].as_f64().unwrap();
        let est_w = frame::commands::estimate_w(expected_labels[i], 11.0).max(1.0);
        assert!((label["bounds"]["x"].as_f64().unwrap() - ax).abs() < 1e-6);
        assert!((label["bounds"]["y"].as_f64().unwrap() - ay).abs() < 1e-6);
        assert!((label["bounds"]["w"].as_f64().unwrap() - est_w).abs() < 1e-6);
        assert!((label["bounds"]["h"].as_f64().unwrap() - 11.0).abs() < 1e-6);
    }

    // Selection dimming & block-level zoom do not dim layer-band commands and keep them at full LOD.
    let zoomed_sel = frame_json(&[
        "--lang",
        "zh",
        "--zoom",
        "0.12",
        "--camera",
        "0,0",
        "--select",
        "{:kind :class :id :api}",
    ]);
    assert_eq!("blocks", zoomed_sel["lod"]);
    let zs_prefix = &zoomed_sel["world"].as_array().unwrap()[..6];
    assert!(zs_prefix.iter().all(|w| {
        matches!(w["kind"].as_str(), Some("rule" | "level"))
            && w["lod"] == "full"
            && w["owner"].is_null()
            && w["dimmed"] == false
    }));

    // Single-level drilled view ([:core], level 0 only) emits zero ownerless layer-band commands.
    let core = frame_json(&["--lang", "zh", "--focus", "[:core]"]);
    assert!(
        !core["world"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["owner"].is_null() && matches!(w["kind"].as_str(), Some("rule" | "level"))),
        "single-level view must omit decorative layer-band rules and labels"
    );

    // Multi-layer proposal emits ownerless layer-band commands before its packages/classes.
    let proposal = frame_json(&[
        "--lang",
        "zh",
        "--extra",
        "{:proposal true :proposal-id :p-shop}",
    ]);
    let prop_world = proposal["world"].as_array().unwrap();
    let prop_first_box = prop_world
        .iter()
        .position(|w| matches!(w["kind"].as_str(), Some("package" | "class")))
        .unwrap();
    let prop_labels: Vec<&str> = prop_world[..prop_first_box]
        .iter()
        .filter(|w| w["kind"] == "level")
        .map(|w| w["text"].as_str().unwrap())
        .collect();
    assert_eq!(vec!["Api · Store", "Core"], prop_labels);
}
