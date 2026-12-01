use mutator::sites;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mutate/lua")
        .canonicalize()
        .expect("the Lua fixtures are checked in")
}

#[test]
fn lua_site_discovery_finds_sites_and_forms_across_fixture_modules() {
    let root = fixtures().join("project");
    let mut total = 0;
    for name in ["src/calc.lua", "src/odd name.lua", "nested/lib/mathx.lua"] {
        let path = root.join(name);
        let source = quality_core::grammar::read_source(&path).unwrap();
        let (found, forms) = sites::discover(&source, &path, &root, name).unwrap();
        assert!(!found.is_empty(), "{name} should have sites");
        assert!(!forms.is_empty(), "{name} should have forms");
        assert!(
            found
                .iter()
                .all(|s| s.file == name && !s.mutation_id.is_empty())
        );
        total += found.len();
    }
    assert_eq!(total, 16);
}

struct Module(PathBuf);
impl Module {
    fn new(name: &str) -> Module {
        let directory =
            std::env::temp_dir().join(format!("lua-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        for spec in ["a_spec.lua", "b_spec.lua", "c_spec.lua", "d_spec.lua"] {
            let path = directory.join("spec").join(spec);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "it('x', function() end)\n").unwrap();
        }
        std::fs::create_dir_all(directory.join("src")).unwrap();
        std::fs::write(directory.join("src/x.lua"), "return {}\n").unwrap();
        Module(directory)
    }
    fn source(&self) -> PathBuf {
        self.0.join("src/x.lua")
    }
    fn canonical(&self) -> String {
        mutator::lua::canonical(&self.source())
    }
}
impl Drop for Module {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn lua_publication_decode_validation_and_unsafe_fallback() {
    let module = Module::new("decode");
    let pending = r#"{"version":2,"complete":true,"unsafe":false,"specs":{"spec/a_spec.lua":0.2,"spec/b_spec.lua":0.1},"lines":{"src/x.lua":{"4":{"spec/a_spec.lua":true},"5":{"spec/a_spec.lua":true,"spec/b_spec.lua":true}}},"fallback":{"src/x.lua":{"6":true}}}"#;
    let membership = mutator::lua::decode(pending, &module.0).unwrap();
    assert_eq!(membership.specs["spec/a_spec.lua"], 0.2);
    assert_eq!(membership.lines[&module.canonical()][&5].len(), 2);
    assert!(membership.fallback[&module.canonical()].contains(&6));

    for bad in [
        "{}",
        "not json",
        r#"{"version":1,"complete":true,"unsafe":false,"specs":{"spec/a_spec.lua":1},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":false,"unsafe":false,"specs":{"spec/a_spec.lua":1},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":true,"unsafe":false,"specs":{},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":true,"unsafe":false,"specs":{"spec/a_spec.lua":-1},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":true,"unsafe":false,"specs":{"../outside_spec.lua":1},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":true,"unsafe":false,"specs":{"spec/missing_spec.lua":1},"lines":{},"fallback":{}}"#,
        r#"{"version":2,"complete":true,"unsafe":false,"specs":{"spec/a_spec.lua":1},"lines":{"src/x.lua":{"0":{"spec/a_spec.lua":true}}},"fallback":{}}"#,
    ] {
        assert!(mutator::lua::decode(bad, &module.0).is_err(), "{bad}");
    }

    let unsafe_pub = r#"{"version":2,"complete":true,"unsafe":true,"specs":{"spec/a_spec.lua":1},"lines":{"src/x.lua":{"4":{"spec/a_spec.lua":true}}},"fallback":{}}"#;
    let m = mutator::lua::decode(unsafe_pub, &module.0).unwrap();
    let mut hits = std::collections::BTreeMap::new();
    hits.insert(
        module.canonical(),
        m.lines[&module.canonical()].keys().copied().collect(),
    );
    let index = mutator::lua::Index {
        directory: module.0.clone(),
        command: vec!["busted".into()],
        specs: m.specs,
        lines: m.lines,
        fallback: m.fallback,
        hits,
        overhead: 0.0,
        seconds: 0.0,
        fresh: false,
    };
    assert!(index.fallback[&module.canonical()].contains(&4));
    assert_eq!(index.select(&module.source(), 4), None);
}

#[test]
fn lua_index_selection_merge_crlf_and_scheduling() {
    let module = Module::new("select");
    let pending = |spec: &str, line: usize| {
        format!(
            r#"{{"version":2,"complete":true,"unsafe":false,"specs":{{"spec/{spec}":0.1}},"lines":{{"src/x.lua":{{"{line}":{{"spec/{spec}":true}}}}}},"fallback":{{}}}}"#
        )
    };
    let merged = mutator::lua::merge(vec![
        mutator::lua::decode(&pending("a_spec.lua", 3), &module.0).unwrap(),
        mutator::lua::decode(&pending("c_spec.lua", 4), &module.0).unwrap(),
        mutator::lua::decode(&pending("d_spec.lua", 4), &module.0).unwrap(),
    ]);
    assert_eq!(merged.lines[&module.canonical()][&4].len(), 2);

    let mut specs = merged.specs;
    specs.insert("spec/b_spec.lua".into(), 0.1);
    let index = mutator::lua::Index {
        directory: module.0.clone(),
        command: vec!["busted".into()],
        specs,
        lines: merged.lines,
        fallback: std::collections::BTreeMap::new(),
        hits: std::collections::BTreeMap::new(),
        overhead: 1.0,
        seconds: 0.0,
        fresh: false,
    };
    assert_eq!(
        index.select(&module.source(), 3),
        Some(vec!["spec/a_spec.lua".into()])
    );
    assert_eq!(index.select(&module.source(), 9), None);
    assert_eq!(
        index.covering_first(&module.source(), &[3, 4, 9]),
        vec![
            "spec/a_spec.lua",
            "spec/c_spec.lua",
            "spec/d_spec.lua",
            "spec/b_spec.lua"
        ]
    );

    // CRLF stats merge produces LF-only summed output.
    let dir = module.0.join("crlf");
    std::fs::create_dir_all(&dir).unwrap();
    let p1 = dir.join("s1.out");
    let p2 = dir.join("s2.out");
    let out = dir.join("merged.out");
    std::fs::write(&p1, "4:src/calc.lua\r\n1 0 2 0 \r\n").unwrap();
    std::fs::write(&p2, "4:src/calc.lua\r\n0 1 0 5 \r\n").unwrap();
    quality_core::runners::lua::merge_stats(&[p1, p2], &out).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"4:src/calc.lua\n1 1 2 5 \n");

    // Survivors-first ordering, queue sharing, and busted task plan.
    let named = |name: &str, line: usize| sites::Site {
        file: "src/calc.lua".into(),
        namespace: "calc".into(),
        form_id: format!("defn/{name}"),
        name: name.into(),
        line,
        start: line,
        end: line + 1,
        original: "1".into(),
        mutant: "0".into(),
        category: "number".into(),
        mutation_id: name.into(),
    };
    let mut selected = vec![
        named("survivor-a", 1),
        named("killed", 2),
        named("survivor-b", 3),
    ];
    let outcomes = std::collections::BTreeMap::from([
        ("survivor-a".into(), "survived".into()),
        ("survivor-b".into(), "survived".into()),
        ("killed".into(), "killed".into()),
    ]);
    mutator::lua::survivors_first(&mut selected, &outcomes);
    let order: Vec<&str> = selected.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(order, ["survivor-a", "survivor-b", "killed"]);

    assert!(mutator::shares_queue(Path::new("src/a.lua"), None, false));
    assert!(!mutator::shares_queue(
        Path::new("src/a.lua"),
        Some("make test"),
        false
    ));
    assert!(!mutator::shares_queue(Path::new("src/a.lua"), None, true));
    assert!(!mutator::shares_queue(Path::new("src/a.rs"), None, false));

    let command = mutator::lua::plan(&module.0, Some("task with spaces"));
    let start = command.iter().position(|a| a == "--").unwrap();
    assert_eq!(
        &command[start..],
        ["--", "busted", "--ignore-lua", "--run", "task with spaces"]
    );
}
