use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::resident::{centre_of, opened};

fn temp_dir(label: &str) -> PathBuf {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "uml-resident-ov-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn source_project(label: &str) -> PathBuf {
    let dir = temp_dir(label);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("diagram.edn"),
        r#"{:hierarchical true :title "Shop" :prefix "shop" :levels [[core]] :order [core] :omit []
 :classes [{:id :core :name "core" :ns "shop.core" :lang :rust :level 0}
           {:id :core.order :name "order" :ns "shop.core.order" :lang :rust :level 0
            :file "src/order.rs" :crap {:mu 4 :max 8 :sigma 1.5} :killed 7 :survived 2 :uncovered 3
            :ops [{:name "place" :text "place()"} {:name "cancel" :text "cancel()"}
                  {:name "op1" :text "op1()"} {:name "op2" :text "op2()"}
                  {:name "op3" :text "op3()"} {:name "op4" :text "op4()"}
                  {:name "op5" :text "op5()"} {:name "op6" :text "op6()"}]}
           {:id :core.plain :name "plain" :ns "shop.core.plain" :lang :rust :level 0}]
 :edges [{:from :core.order :to :core :kind :dependency}]
 :proposals [{:id :p-shop :name "2026-10-24 10:00:00"
              :layers [{:id :domain :label "Domain" :nses [core]}] :omit []}]}
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/order.rs"),
        "pub struct Order { pub id: u64 }\nimpl Order {\n\tpub fn place(&mut self) -> u64 { self.id }\n}\n",
    )
    .unwrap();
    dir
}

#[test]
fn card_open_scroll_close_source_and_language_localization() {
    let dir = source_project("overlays");
    let mut r = opened(&dir);

    assert_eq!(
        Value::Null,
        r.ask(2, json!({"action": "card"}), "card")["card"]
    );
    assert!(
        r.ask(3, json!({"action": "inspector"}), "error")["message"]
            .as_str()
            .unwrap()
            .contains("inspector")
    );

    // Double-clicking a drillable namespace drills in; double-clicking a leaf opens its card.
    let drill = r.ask(4, json!({"action": "drill-in", "id": ":core"}), "frame");
    let pt = centre_of(&drill, ":core.order");
    r.ask(5, json!({"action": "open-card", "at": pt}), "frame");
    let card = r.ask(6, json!({"action": "card", "viewHeight": 120}), "card")["card"].clone();
    assert_eq!(json!(":core.order"), card["id"]);
    assert!(card["maxScroll"].as_f64().unwrap() > 0.0);

    r.ask(
        7,
        json!({"action": "scroll-card", "delta": 1, "viewHeight": 120}),
        "frame",
    );
    let scrolled = r.ask(8, json!({"action": "card", "viewHeight": 120}), "card")["card"].clone();
    assert_eq!(json!(48.0), scrolled["scroll"]);

    // Open source on module and member declaration line.
    let member = r.ask(
        9,
        json!({"action": "open-source", "id": ":core.order", "member": "place"}),
        "source",
    )["source"]
        .clone();
    assert_eq!(json!(3), member["line"]);
    assert_eq!(json!("rust"), member["lang"]);
    assert_eq!(
        json!(
            "pub struct Order { pub id: u64 }\nimpl Order {\n\tpub fn place(&mut self) -> u64 { self.id }\n}\n"
        ),
        member["text"]
    );
    assert!(member.get("rows").is_none());

    // Language switch changes frame no-data marker.
    let zh = r.ask(10, json!({"action": "language", "language": "zh"}), "frame");
    assert_eq!(
        json!("无数据"),
        zh["frame"]["world"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == "no-data")
            .unwrap()["text"]
    );
    let en = r.ask(11, json!({"action": "language", "language": "en"}), "frame");
    assert_eq!(
        json!("No data"),
        en["frame"]["world"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["kind"] == "no-data")
            .unwrap()["text"]
    );
    r.ask(12, json!({"action": "close-card"}), "frame");
    assert_eq!(
        Value::Null,
        r.ask(13, json!({"action": "card"}), "card")["card"]
    );

    r.finish();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn source_parent_traversal_and_windows_junction_escapes_are_refused() {
    let dir = source_project("escape");
    let outside = temp_dir("outside");
    std::fs::write(outside.join("secret.rs"), "pub fn secret() {}\n").unwrap();

    // Parent traversal refusal.
    let ir = std::fs::read_to_string(dir.join("diagram.edn"))
        .unwrap()
        .replace("src/order.rs", "../outside/secret.rs");
    std::fs::write(dir.join("diagram.edn"), ir).unwrap();
    let mut r = opened(&dir);
    r.ask(2, json!({"action": "drill-in", "id": ":core"}), "frame");
    r.ask(
        3,
        json!({"action": "open-source", "id": ":core.order"}),
        "error",
    );
    r.finish();

    // Junction outside project refusal.
    let link = dir.join("linked");
    let status = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
    let ir = std::fs::read_to_string(dir.join("diagram.edn"))
        .unwrap()
        .replace("../outside/secret.rs", "linked/secret.rs");
    std::fs::write(dir.join("diagram.edn"), ir).unwrap();
    let mut r2 = opened(&dir);
    r2.ask(2, json!({"action": "drill-in", "id": ":core"}), "frame");
    r2.ask(
        3,
        json!({"action": "open-source", "id": ":core.order"}),
        "error",
    );
    r2.finish();

    std::fs::remove_dir(&link).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);
}
