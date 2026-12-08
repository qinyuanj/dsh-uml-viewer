use std::path::PathBuf;

fn base() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutate/sites")
}

fn discover(relative: &str) -> (Vec<mutator::sites::Site>, Vec<mutator::sites::Form>) {
    let root = base();
    let path = root.join(relative);
    let source = std::fs::read_to_string(&path).unwrap();
    mutator::sites::discover(&source, &path, &root, relative).unwrap()
}

fn pairs(relative: &str) -> Vec<(String, String, String)> {
    discover(relative)
        .0
        .into_iter()
        .map(|s| (s.original, s.mutant, s.category.to_string()))
        .collect()
}

#[test]
fn python_and_typescript_site_discovery_and_application() {
    let has = |relative: &str, original: &str, mutant: &str| {
        pairs(relative)
            .iter()
            .any(|(o, m, _)| o == original && m == mutant)
    };
    assert!(has("src/demo/app.py", "and", "or"));
    assert!(has("src/demo/app.py", "not", ""));
    assert!(!has("src/demo/app.py", "True", "False"));
    assert!(has("src/ts/app.ts", "===", "!=="));
    assert!(has("src/ts/app.ts", "&&", "||"));

    let bitwise: Vec<_> = [
        ("^", "|", "bitwise"),
        ("&", "|", "bitwise"),
        ("|", "&", "bitwise"),
        ("<<", ">>", "bitwise"),
        (">>", "<<", "bitwise"),
        ("%", "*", "arithmetic"),
    ]
    .iter()
    .map(|(o, m, c)| (o.to_string(), m.to_string(), c.to_string()))
    .collect();
    assert_eq!(pairs("src/demo/bitwise.py"), bitwise);
    assert_eq!(pairs("src/ts/bitwise.ts"), bitwise);

    for relative in ["src/ts/shift.ts", "src/ts/shift.tsx"] {
        assert_eq!(
            pairs(relative),
            vec![(">>>".into(), "<<".into(), "bitwise".into())],
            "{relative}"
        );
        let source = std::fs::read_to_string(base().join(relative)).unwrap();
        let (sites, _) = discover(relative);
        assert_eq!(
            mutator::sites::apply_site(&source, &sites[0]),
            "export function mix(a: number, b: number) { return a << b; }\n"
        );
    }

    for relative in [
        "src/demo/assign.py",
        "src/ts/assign.ts",
        "src/demo/strings.py",
        "src/demo/annotation.py",
        "src/ts/union.ts",
        "src/demo/identity.py",
        "src/ts/identity.ts",
    ] {
        assert_eq!(pairs(relative), Vec::new(), "{relative}");
    }
    assert_eq!(
        pairs("src/demo/union_runtime.py"),
        vec![("|".into(), "&".into(), "bitwise".into())]
    );

    let utf8_src = std::fs::read_to_string(base().join("src/demo/utf8.py")).unwrap();
    let (utf8_sites, _) = discover("src/demo/utf8.py");
    assert_eq!(utf8_sites.len(), 1);
    assert_eq!(
        mutator::sites::apply_site(&utf8_src, &utf8_sites[0]),
        "def mask(a, b):\n    label = \"雪\"\n    return a | b\n"
    );

    let (board, _) = discover("src/demo/board.py");
    assert!(board.iter().all(|s| s.namespace == "demo.board.Board"));
    assert!(
        board
            .iter()
            .any(|s| s.name == "_hide" && s.form_id == "defn-/_hide")
    );
    assert!(
        board
            .iter()
            .any(|s| s.name == "place" && s.form_id == "defn/place")
    );

    let literals = |relative: &str| -> Vec<(String, String)> {
        pairs(relative)
            .into_iter()
            .map(|(o, m, _)| (o, m))
            .collect()
    };
    assert_eq!(
        literals("src/demo/literals.py"),
        [("0", "1"), ("1", "0"), ("True", "False"), ("False", "True")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(
        literals("src/ts/literals.ts"),
        [("0", "1"), ("1", "0"), ("true", "false"), ("false", "true")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
    );
}
