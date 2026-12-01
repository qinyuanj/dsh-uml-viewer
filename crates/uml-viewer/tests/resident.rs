use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn shop_ir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../frame/tests/fixtures/shop/shop.ir.edn")
}

fn project(label: &str) -> PathBuf {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "uml-resident-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(shop_ir(), dir.join("diagram.edn")).unwrap();
    dir
}

pub(crate) struct Resident {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
}

impl Resident {
    pub(crate) fn start(project: &Path) -> Resident {
        let mut child = Command::new(env!("CARGO_BIN_EXE_uml-viewer"))
            .arg("resident")
            .current_dir(project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.unwrap();
                let value: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
                if tx.send(value).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        Resident {
            child,
            stdin,
            lines,
        }
    }

    pub(crate) fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    pub(crate) fn expect(&self, event: &str) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(20))
            .expect("resident answered");
        assert_eq!(Some(event), line["event"].as_str(), "{line}");
        assert_eq!(json!(1), line["version"], "{line}");
        line
    }

    pub(crate) fn ask(&mut self, seq: i64, mut action: Value, event: &str) -> Value {
        action["version"] = json!(1);
        action["seq"] = json!(seq);
        self.send_raw(&action.to_string());
        let line = self.expect(event);
        assert_eq!(json!(seq), line["seq"], "{line}");
        line
    }

    pub(crate) fn finish(mut self) {
        drop(self.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

pub(crate) fn opened(project: &Path) -> Resident {
    let mut resident = Resident::start(project);
    let ready = resident.expect("ready");
    assert_eq!(json!("dsh-uml-viewer/resident"), ready["schema"]);
    let frame = resident.ask(
        1,
        json!({"action": "open", "viewport": {"width": 1220, "height": 884}}),
        "frame",
    );
    assert_eq!(
        json!("dsh-uml-viewer/scene-frame"),
        frame["frame"]["schema"]
    );
    resident
}

pub(crate) fn items<'a>(frame: &'a Value, kind: &str) -> Vec<&'a Value> {
    frame["frame"]["world"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == kind)
        .collect()
}

fn classes(frame: &Value) -> Vec<String> {
    items(frame, "class")
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_owned())
        .collect()
}

pub(crate) fn centre_of(frame: &Value, id: &str) -> [f64; 2] {
    let class = items(frame, "class")
        .into_iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no class {id}"));
    let r = &class["rect"];
    [
        r["x"].as_f64().unwrap() + r["w"].as_f64().unwrap() / 2.0,
        r["y"].as_f64().unwrap() + r["h"].as_f64().unwrap() / 2.0,
    ]
}

#[test]
fn resident_navigation_declutter_select_search_locate_and_context() {
    let dir = project("nav");
    let mut r = opened(&dir);

    let drill = r.ask(2, json!({"action": "drill-in", "id": ":core"}), "frame");
    assert!(classes(&drill).contains(&":core.order".to_owned()));
    let state = r.ask(3, json!({"action": "save"}), "state");
    assert_eq!(json!("Shop"), state["breadcrumbs"][0]["name"]);
    assert_eq!(json!("core"), state["breadcrumbs"][1]["name"]);

    let back = r.ask(4, json!({"action": "back", "target": null}), "frame");
    assert!(classes(&back).contains(&":api".to_owned()));

    let tri = r.ask(
        5,
        json!({"action": "declutter", "mode": "triangles"}),
        "frame",
    );
    assert!(
        tri["frame"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] == "indicator")
    );
    r.ask(
        6,
        json!({"action": "declutter", "mode": "sideways"}),
        "error",
    );
    r.ask(7, json!({"action": "declutter", "mode": "full"}), "frame");

    let sel = r.ask(
        8,
        json!({"action": "select", "at": centre_of(&back, ":api")}),
        "frame",
    );
    assert!(
        items(&sel, "class")
            .iter()
            .any(|c| c["id"] == ":api" && c["selected"] == true)
    );

    let found = r.ask(9, json!({"action": "search", "query": "order"}), "search");
    assert!(
        found["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == ":core.order")
    );
    let loc = r.ask(
        10,
        json!({"action": "locate", "id": ":core.order"}),
        "frame",
    );
    assert!(classes(&loc).contains(&":core.order".to_owned()));

    let ctx = r.ask(
        11,
        json!({"action": "context", "proposalId": ":p-shop"}),
        "context",
    );
    assert_eq!(json!("proposal"), ctx["context"]["kind"]);
    r.expect("frame");
    r.ask(
        12,
        json!({"action": "context", "proposalId": null}),
        "context",
    );
    r.expect("frame");

    r.finish();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn resident_waiting_missing_save_restore_hot_reload_and_error_recovery() {
    let dir = project("lifecycle");
    let diagram = dir.join("diagram.edn");
    std::fs::remove_file(&diagram).unwrap();

    // Waiting open -> missing status -> display clears status -> save/restore -> hot-reload.
    let mut r = Resident::start(&dir);
    r.expect("ready");
    r.ask(
        1,
        json!({"action": "open", "waiting": true, "viewport": {"width": 1220, "height": 884}}),
        "frame",
    );
    let st = r.ask(2, json!({"action": "save"}), "state");
    assert_eq!(json!("waiting-display"), st["status"]["code"]);

    std::fs::copy(shop_ir(), &diagram).unwrap();
    r.ask(
        3,
        json!({"action": "display", "path": "diagram.edn"}),
        "frame",
    );
    r.ask(4, json!({"action": "drill-in", "id": ":core"}), "frame");
    let saved = r.ask(5, json!({"action": "save"}), "state");
    assert!(saved["status"].is_null());

    // Malformed JSON and unknown action return error without killing the session.
    r.send_raw("{not json");
    r.expect("error");
    r.ask(6, json!({"action": "unknown-op"}), "error");

    // Hot-reload on diagram edit emits an unprompted frame.
    let edited = std::fs::read_to_string(&diagram)
        .unwrap()
        .replace("\"Shop\"", "\"Shop2\"");
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&diagram, edited).unwrap();
    let reloaded = r.expect("frame");
    assert!(reloaded["seq"].is_null());
    let saved = r.ask(7, json!({"action": "save"}), "state");
    r.finish();

    // Reopen with saved state restores focus and loadedDiagram fingerprint.
    let mut r2 = Resident::start(&dir);
    r2.expect("ready");
    let restored = r2.ask(
        1,
        json!({"action": "open", "waiting": true, "state": saved["state"], "viewport": {"width": 1220, "height": 884}}),
        "frame",
    );
    assert!(classes(&restored).contains(&":core.order".to_owned()));
    r2.finish();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn resident_missing_file_status_and_oversized_line_cap() {
    let dir = project("missing");
    std::fs::remove_file(dir.join("diagram.edn")).unwrap();
    let mut r = Resident::start(&dir);
    r.expect("ready");
    r.ask(
        1,
        json!({"action": "open", "viewport": {"width": 1220, "height": 884}}),
        "frame",
    );
    let st = r.ask(2, json!({"action": "save"}), "state");
    assert_eq!(json!("missing-file"), st["status"]["code"]);

    // Oversized line stops the session with an error event.
    let huge = format!(
        "{{\"version\":1,\"seq\":3,\"action\":\"search\",\"query\":\"{}\"}}",
        "a".repeat(16 * 1024 * 1024 + 64)
    );
    r.send_raw(&huge);
    let err = r.expect("error");
    assert!(err["message"].as_str().unwrap().contains("bytes"), "{err}");
    drop(r.stdin.take());
    let _ = r.child.wait();
    let _ = std::fs::remove_dir_all(dir);
}
