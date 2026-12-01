use std::collections::BTreeMap;
use std::path::PathBuf;

fn base() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mutate/sites/gjc")
}

/// Per-file (sites, forms, private forms, namespaces) for Go, Java and Clojure.
#[test]
fn go_java_and_clojure_site_discovery_counts_and_namespaces() {
    let cases: &[(&str, usize, usize, usize, &[&str])] = &[
        ("go/demo.go", 7, 2, 0, &["demo", "demo.Widget"]),
        ("go/hide.go", 1, 1, 1, &["demo"]),
        ("go/mix.go", 0, 1, 0, &[]),
        ("go/demo/more.go", 29, 4, 1, &["demo", "demo.Widget"]),
        ("go/mod/inner/in.go", 2, 1, 0, &["example.com/mod/inner"]),
        ("java/Mix.java", 0, 1, 0, &[]),
        ("java/demo/Board.java", 9, 2, 1, &["demo.Board"]),
        ("java/demo/Math.java", 3, 1, 0, &["demo.Math"]),
        ("src/demo/broken.clj", 2, 1, 0, &["demo.broken"]),
        ("src/demo/close.clj", 4, 2, 0, &["demo.close"]),
        ("src/demo/core.clj", 7, 2, 1, &["demo.core"]),
        ("src/demo/crlf.clj", 5, 1, 0, &["demo.crlf"]),
        ("src/demo/extra.cljc", 5, 2, 0, &["demo.extra"]),
        ("src/demo/mix.clj", 0, 1, 0, &[]),
        ("src/demo/quotes.clj", 0, 1, 0, &[]),
    ];
    for (rel, sites, forms, private, namespaces) in cases {
        let path = base().join(rel);
        let source = std::fs::read_to_string(&path).unwrap();
        let (found, found_forms) = mutator::sites::discover(&source, &path, &base(), rel).unwrap();
        assert_eq!(found.len(), *sites, "{rel} sites");
        assert_eq!(found_forms.len(), *forms, "{rel} forms");
        assert_eq!(
            found_forms.iter().filter(|f| f.private).count(),
            *private,
            "{rel} private"
        );
        let ns: std::collections::BTreeSet<&str> =
            found.iter().map(|s| s.namespace.as_str()).collect();
        assert_eq!(
            ns.into_iter().collect::<Vec<_>>(),
            *namespaces,
            "{rel} namespaces"
        );
        assert!(
            found
                .iter()
                .all(|s| s.file == *rel && !s.mutation_id.is_empty()),
            "{rel}"
        );
    }

    let categories = |rel: &str| -> BTreeMap<String, usize> {
        let path = base().join(rel);
        let source = std::fs::read_to_string(&path).unwrap();
        mutator::sites::discover(&source, &path, &base(), rel)
            .unwrap()
            .0
            .iter()
            .fold(BTreeMap::new(), |mut m, s| {
                *m.entry(s.category.to_string()).or_default() += 1;
                m
            })
    };
    let expect = |pairs: &[(&str, usize)]| -> BTreeMap<String, usize> {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    };
    assert_eq!(
        categories("java/demo/Edges.java"),
        expect(&[
            ("arithmetic", 12),
            ("boolean", 3),
            ("comparison", 4),
            ("constant", 17),
            ("equality", 3),
            ("logical", 5),
            ("unary", 3)
        ])
    );
    assert_eq!(
        categories("src/demo/heads.clj"),
        expect(&[
            ("arithmetic", 22),
            ("boolean", 7),
            ("coercion", 2),
            ("comparison", 4),
            ("conditional", 7),
            ("constant", 62),
            ("equality", 2),
            ("logical", 2),
            ("numeric", 2),
            ("predicate", 7),
            ("seq", 10)
        ])
    );

    let math = base().join("java/demo/Math.java");
    let source = std::fs::read_to_string(&math).unwrap();
    let (sites, _) =
        mutator::sites::discover(&source, &math, &base(), "java/demo/Math.java").unwrap();
    assert_ne!(mutator::sites::apply_site(&source, &sites[0]), source);
}
