use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use edn::Value;
use scene::document::{self, MailBoundary, ViewState};

use crate::metrics;

pub struct DisplayBoundary {
    root: PathBuf,
    loaded_digest: RefCell<Option<String>>,
    preloaded: RefCell<Option<(String, String, Value)>>,
}

impl DisplayBoundary {
    /// Relative display paths resolve against the project `root`.
    pub fn new(root: &Path) -> DisplayBoundary {
        DisplayBoundary {
            root: root.to_path_buf(),
            loaded_digest: RefCell::new(None),
            preloaded: RefCell::new(None),
        }
    }

    pub(crate) fn with_preloaded(
        root: &Path,
        canonical_path: String,
        text: String,
        doc: Value,
    ) -> DisplayBoundary {
        DisplayBoundary {
            root: root.to_path_buf(),
            loaded_digest: RefCell::new(None),
            preloaded: RefCell::new(Some((canonical_path, text, doc))),
        }
    }
}

pub(crate) fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// `std::fs::canonicalize` stripping Windows verbatim prefixes (`\\?\` / `\\?\UNC\`).
pub fn canonical(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(local) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(local);
    }
    resolved
}

impl DisplayBoundary {
    pub(crate) fn loaded_digest(&self) -> Option<String> {
        self.loaded_digest.borrow().clone()
    }
}

/// The filesystem path a display request names, in the one spelling a session
/// persists. A relative path joins the project root with `Path::join`, not a
/// formatted `/`: `std::fs` accepts `/` on Windows, so a formatted join is
/// stored as the view's path and only surfaces when a restore resolves the
/// same diagram under its native spelling. The result is canonicalized here,
/// once, so two spellings of one file (`./x.edn`, a `..` segment, a symlinked
/// or short-named root) cannot save two session states. A rooted or
/// drive/UNC-prefixed request names its own location by the Windows path
/// rules (`C:\x`, `\\srv\sh\x`, `\x` from the drive root) and is kept as
/// given: joining it would drop the base and silently resolve it relative.
fn display_path(base: &Path, path: &str) -> PathBuf {
    let given = Path::new(path);
    let named = match given.components().next() {
        Some(Component::Prefix(_) | Component::RootDir) => given.to_path_buf(),
        _ => base.join(given),
    };
    canonical(&named)
}

impl MailBoundary for DisplayBoundary {
    fn resolve(&self, path: &str, root: Option<&str>) -> String {
        let base = match root {
            Some(root) => Path::new(root),
            None => self.root.as_path(),
        };
        display_path(base, path).to_string_lossy().into_owned()
    }

    fn canonical(&self, path: &str) -> String {
        canonical(Path::new(path)).to_string_lossy().into_owned()
    }

    fn load(&self, path: &str) -> Option<ViewState> {
        let (text, doc) = match self.preloaded.borrow_mut().take() {
            Some((cached_path, text, doc)) if cached_path == path => (text, doc),
            _ => {
                let text = std::fs::read_to_string(path).ok()?;
                let doc = scene::ir::read_document(&text).ok()?;
                (text, doc)
            }
        };
        let mtime = scene::snapshots::stamp(Path::new(path));
        let (snapshots, stamp) = metrics::snapshot(&self.root);
        let mut state = document::new_state(
            doc,
            mtime.map(Value::String),
            None,
            Some(&crate::view_options()),
            &snapshots,
            Some(stamp),
        );
        state.path = Some(path.to_owned());
        state.project_root = Some(self.root.to_string_lossy().into_owned());
        *self.loaded_digest.borrow_mut() = Some(digest(&text));
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use edn::record::get;

    #[test]
    fn display_paths_resolve_canonicalize_and_persist_natively() {
        let dir = std::env::temp_dir().join(format!("uml-mail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("second.edn"), "{:title \"Second\"}").unwrap();
        let root = canonical(&dir);
        assert!(!root.to_string_lossy().starts_with(r"\\?\"));
        let boundary = DisplayBoundary::new(&root);
        assert_eq!("C:/x.edn", boundary.resolve("C:/x.edn", None));
        let loaded = boundary
            .load(&boundary.resolve("second.edn", None))
            .unwrap();
        assert_eq!(
            Some(&Value::String("Second".into())),
            get(loaded.document.as_ref().unwrap(), "title")
        );

        let mut session = crate::Session::open(
            root.clone(),
            root.join("diagram.edn"),
            crate::Start::Waiting,
        )
        .unwrap();
        let mut saved_with = |path: &str| {
            let mut cmd = Value::Map(vec![]);
            cmd.assoc(Value::keyword("op"), Value::keyword("display"));
            cmd.assoc(Value::keyword("path"), Value::String(path.to_owned()));
            session.apply_command(&cmd);
            session.saved_state()["diagram"].clone()
        };
        let plain = saved_with("second.edn");
        assert_eq!(plain, saved_with("./second.edn"));
        assert_eq!(
            plain,
            saved_with(&root.join("second.edn").to_string_lossy())
        );
        assert!(!plain.as_str().unwrap().contains('/'));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn display_load_ignores_parent_metrics_outside_project_root() {
        let base = std::env::temp_dir().join(format!("uml-parent-metrics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let parent_metrics = base.join(".metrics");
        let child_root = base.join("nested").join("project");
        std::fs::create_dir_all(&parent_metrics).unwrap();
        std::fs::create_dir_all(&child_root).unwrap();
        std::fs::write(
            parent_metrics.join("crap.edn"),
            "{:version 1 :functions [{:ns \"app.alpha\" :name \"f\" :crap 10.0 :cc 2 :cov 0.5}]}",
        )
        .unwrap();
        std::fs::write(
            child_root.join("diagram.edn"),
            "{:title \"Child\" :classes [{:id :alpha :ns \"app.alpha\" :name \"Alpha\"}] :edges []}",
        )
        .unwrap();

        let root = canonical(&child_root);
        let boundary = DisplayBoundary::new(&root);
        let loaded = boundary
            .load(&boundary.resolve("diagram.edn", None))
            .unwrap();
        assert!(
            loaded.snapshots.is_empty(),
            "parent .metrics must not leak into child project root"
        );
        assert_eq!(Some(Value::String("[]".into())), loaded.metrics_stamp);
        let _ = std::fs::remove_dir_all(base);
    }
}
