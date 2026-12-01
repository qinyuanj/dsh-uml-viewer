use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !matches!(
                name.as_ref(),
                ".git" | "target" | ".uml-viewer" | ".claude" | ".scratch" | "node_modules"
            ) {
                collect(&path, out);
            }
        } else if name.ends_with(".edn") {
            out.push(path);
        }
    }
}

fn ascii_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04X}"));
            }
        }
    }
    out
}

#[test]
fn repository_edn_files_round_trip_stably_and_skip_scratch_trees() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let mut files = Vec::new();
    collect(&repo, &mut files);
    files.sort();
    assert!(!files.is_empty(), "found no repository EDN files");

    let mut escaped = 0;
    for file in &files {
        let value = edn::parse(&std::fs::read_to_string(file).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let encoded = edn::encode(&value).unwrap();
        let again = edn::parse(&encoded).unwrap();
        assert_eq!(value, again, "{}", file.display());
        assert_eq!(encoded, edn::encode(&again).unwrap(), "{}", file.display());
        if !encoded.is_ascii() {
            escaped += 1;
            assert_eq!(
                value,
                edn::parse(&ascii_escaped(&encoded)).unwrap(),
                "{}",
                file.display()
            );
        }
    }
    assert!(escaped > 0);

    let root = std::env::temp_dir().join(format!("uml-edn-walk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".scratch/e2e/node_modules")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/dep")).unwrap();
    std::fs::write(root.join(".scratch/e2e/node_modules/loop.edn"), "{:a 1}").unwrap();
    std::fs::write(root.join("node_modules/dep/d.edn"), "{:b 2}").unwrap();
    std::fs::write(root.join("kept.edn"), "{:ok true}").unwrap();
    let mut found = Vec::new();
    collect(&root, &mut found);
    assert_eq!(found, vec![root.join("kept.edn")]);
    let _ = std::fs::remove_dir_all(&root);
}
