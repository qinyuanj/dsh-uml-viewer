use edn::record::{get, num, seq};
use edn::{Value, parse};
use std::path::{Path, PathBuf};
use std::process::Output;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn run(args: &[&str]) -> Output {
    super::binary(std::iter::once("scene").chain(args.iter().copied()))
}

#[test]
fn scene_cli_exports_geometry_multiple_focuses_metrics_overlay_and_frame_json() {
    let lua_ir = repo().join("fixtures/jvm-goldens/lua.ir.edn");
    let output = run(&["--ir", lua_ir.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = parse(&String::from_utf8_lossy(&output.stdout)).unwrap();
    assert_eq!(Some(&Value::Integer(1)), get(&out, "version"));
    let views = seq(get(&out, "views"));
    assert_eq!(1, views.len());

    let golden = parse(
        &std::fs::read_to_string(repo().join("fixtures/jvm-goldens/lua.geometry.edn")).unwrap(),
    )
    .unwrap();
    let want = &seq(get(&golden, "views"))[0];
    for k in ["w", "h", "min-x", "min-y"] {
        let a = num(get(get(want, "size").unwrap(), k).unwrap()).unwrap();
        let b = num(get(get(&views[0], "size").unwrap(), k).unwrap()).unwrap();
        assert!((a - b).abs() <= 1e-6, "size {k}: {a} vs {b}");
    }

    // Metrics overlay does not shift geometry.
    let overlaid = run(&[
        "--ir",
        lua_ir.to_str().unwrap(),
        "--metrics-root",
        repo().join("lua-fixture").to_str().unwrap(),
    ]);
    assert!(overlaid.status.success());
    let b = parse(&String::from_utf8_lossy(&overlaid.stdout)).unwrap();
    assert_eq!(
        get(&seq(get(&views[0], "classes"))[0], "rect"),
        get(&seq(get(&seq(get(&b, "views"))[0], "classes"))[0], "rect")
    );

    // Repeated --focus writes multiple views to --output.
    let out_path = std::env::temp_dir().join(format!("scene-cli-{}.edn", std::process::id()));
    let multi = run(&[
        "--ir",
        repo()
            .join("fixtures/jvm-goldens/rust.ir.edn")
            .to_str()
            .unwrap(),
        "--focus",
        "[]",
        "--focus",
        "[:rust]",
        "--output",
        out_path.to_str().unwrap(),
    ]);
    assert!(multi.status.success() && multi.stdout.is_empty());
    let mdoc = parse(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    assert_eq!(2, seq(get(&mdoc, "views")).len());
    let _ = std::fs::remove_file(&out_path);

    // --frame emits valid scene-frame JSON.
    let frame = run(&["--frame", "--ir", lua_ir.to_str().unwrap()]);
    assert!(frame.status.success());
    let fj: serde_json::Value = serde_json::from_slice(&frame.stdout).unwrap();
    assert_eq!("dsh-uml-viewer/scene-frame", fj["schema"]);

    // Leveled IR exports :layer-bands only when a view contains >= 2 distinct levels.
    let shop_ir = repo().join("crates/frame/tests/fixtures/shop/shop.ir.edn");
    let leveled = run(&[
        "--ir",
        shop_ir.to_str().unwrap(),
        "--focus",
        "[]",
        "--focus",
        "[:core]",
    ]);
    assert!(leveled.status.success());
    let ldoc = parse(&String::from_utf8_lossy(&leveled.stdout)).unwrap();
    let lviews = seq(get(&ldoc, "views"));
    assert_eq!(2, lviews.len());
    assert_eq!(3, seq(get(&lviews[0], "layer-bands")).len());
    assert!(get(&lviews[1], "layer-bands").is_none());
}

#[test]
fn scene_cli_usage_and_bad_ir_exit_codes() {
    assert_eq!(Some(2), run(&["--focus", "[]"]).status.code());
    assert_eq!(Some(1), run(&["--ir", "missing.edn"]).status.code());
    assert_eq!(
        Some(2),
        run(&["--ir", "x.edn", "--focus", ":not-a-vector"])
            .status
            .code()
    );
}
