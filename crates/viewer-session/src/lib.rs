use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use edn::Value;
use edn::record::{get, num};
use scene::document::{self, ViewState};
use scene::events::{self, Dims};

use frame::{detail, discussion};

pub mod display;
pub mod metrics;
pub mod overlays;
pub mod resident;
pub mod state;
pub mod targets;

pub use resident::run as run_resident;

pub(crate) fn view_options() -> Value {
    Value::Map(vec![(Value::keyword("wide"), Value::Bool(true))])
}

fn restore_state(state: &ViewState, snapshot: &Value) -> ViewState {
    let mut extra = Value::Map(vec![]);
    for key in ["wide", "aspect"] {
        if let Some(value) = get(&state.extra, key) {
            extra.assoc(Value::keyword(key), value.clone());
        }
    }
    for key in ["proposal-id", "proposal", "open-layer", "declutter"] {
        if let Some(value) = get(snapshot, key) {
            extra.assoc(Value::keyword(key), value.clone());
        }
    }
    let mut shaped = ViewState {
        focus: match get(snapshot, "focus") {
            Some(Value::Vector(v)) => v.clone(),
            _ => Vec::new(),
        },
        extra,
        cam_x: get(snapshot, "cam-x").and_then(num).unwrap_or(0.0),
        cam_y: get(snapshot, "cam-y").and_then(num).unwrap_or(0.0),
        zoom: get(snapshot, "zoom").and_then(num).unwrap_or(1.0),
        selected: get(snapshot, "selected").cloned(),
        detail_id: get(snapshot, "detail-id").cloned(),
        ..ViewState::default()
    };
    if let Some(context) = get(snapshot, "discussion-context") {
        shaped.discussion_context = Some(context.clone());
    }
    let mut restored = document::restore_session(state, &shaped);
    if get(snapshot, "discussion-context").is_none() {
        restored.discussion_context = state.discussion_context.clone();
    }
    restored.mail_seen = get(snapshot, "mail-seen")
        .and_then(num)
        .map(|n| n as i64)
        .unwrap_or(state.mail_seen);
    restored
}

pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq)]
pub enum Start {
    Fresh,
    Waiting,
    Restore(Option<Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Canvas {
    Settle,
    Fit,
    Camera { cx: f64, cy: f64, zoom: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Choose(Option<Value>),
    Declutter(Option<Value>),
    CloseCard,
    Locate(Value),
    Drill(Value),
    Back,
    NamespaceTree,
    Select(Option<Value>),
    OpenCard(Option<Value>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub context: Option<Value>,
}

/// The canvas status as a code the panel localizes (#45): the resident names
/// the state, the panel's language files own the text. The frame no longer
/// carries a hint at all (#46, ADR 0015); this code is the only spelling.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusCode {
    WaitingDisplay,
    MissingFile { path: String },
}

impl StatusCode {
    pub fn code(&self) -> &'static str {
        match self {
            StatusCode::WaitingDisplay => "waiting-display",
            StatusCode::MissingFile { .. } => "missing-file",
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            StatusCode::WaitingDisplay => serde_json::json!({"code": self.code()}),
            StatusCode::MissingFile { path } => {
                serde_json::json!({"code": self.code(), "path": path})
            }
        }
    }
}

pub struct Session {
    state: ViewState,
    project_root: PathBuf,
    diagram: PathBuf,
    canvas_status: Option<StatusCode>,
    last_poll: Option<Instant>,
    force_refresh: bool,
    loaded_digest: Option<String>,
}

impl Session {
    pub fn open(project_root: PathBuf, diagram: PathBuf, start: Start) -> Result<Session, String> {
        let mut session = Session {
            state: ViewState::default(),
            project_root,
            diagram,
            canvas_status: None,
            last_poll: None,
            force_refresh: false,
            loaded_digest: None,
        };
        session.load_initial(start)?;
        Ok(session)
    }

    fn load_initial(&mut self, start: Start) -> Result<(), String> {
        let (snapshots, stamp) = metrics::snapshot(&self.project_root);
        let path = self.diagram.to_string_lossy().into_owned();
        let root = self.project_root.to_string_lossy().into_owned();
        if start == Start::Waiting {
            let mut state = document::waiting_state(Some(path), 0);
            state.project_root = Some(root);
            state.revision = 1;
            self.state = state;
            return Ok(());
        }
        let text = match std::fs::read_to_string(&self.diagram) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.state = ViewState {
                    path: Some(path.clone()),
                    project_root: Some(root),
                    revision: 1,
                    ..ViewState::default()
                };
                self.canvas_status = Some(StatusCode::MissingFile { path: path.clone() });
                return Ok(());
            }
            Err(error) => return Err(format!("cannot read {path}: {error}")),
        };
        let doc = scene::ir::read_document(&text).map_err(|e| format!("{path}: {e}"))?;
        self.loaded_digest = Some(display::digest(&text));
        let mtime = scene::snapshots::stamp(&self.diagram);
        let mut state = document::new_state(
            doc,
            mtime.map(Value::String),
            None,
            Some(&view_options()),
            &snapshots,
            Some(stamp),
        );
        state.path = Some(path);
        state.project_root = Some(root);
        match start {
            Start::Restore(Some(snapshot)) => state = restore_state(&state, &snapshot),
            Start::Restore(None) => {}
            _ => state.fit_pending = true,
        }
        self.state = state;
        Ok(())
    }

    pub fn tick(&mut self, at: Instant) -> bool {
        let due = self
            .last_poll
            .is_none_or(|last| at.saturating_duration_since(last) >= POLL_INTERVAL);
        if !(self.force_refresh || due) {
            return false;
        }
        self.force_refresh = false;
        self.last_poll = Some(at);
        let revision = self.state.revision;
        self.reload();
        self.state.revision != revision
    }

    pub fn refresh(&mut self) {
        self.force_refresh = true;
    }

    fn reload(&mut self) {
        if self.state.waiting {
            return;
        }
        let path_text = self.diagram.to_string_lossy().into_owned();
        let Some(mtime) = scene::snapshots::stamp(&self.diagram) else {
            self.canvas_status = Some(StatusCode::MissingFile {
                path: path_text.clone(),
            });
            return;
        };
        let (snapshots, stamp) = metrics::snapshot(&self.project_root);
        let current_mtime = Some(Value::String(mtime));
        if current_mtime == self.state.mtime && Some(stamp.clone()) == self.state.metrics_stamp {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&self.diagram) else {
            self.canvas_status = Some(StatusCode::MissingFile {
                path: path_text.clone(),
            });
            return;
        };
        let (next, reloaded, rejected) =
            document::reload(&self.state, &text, current_mtime, &snapshots, Some(stamp));
        if let Some(reason) = rejected {
            eprintln!("Document reload rejected: {reason}");
        } else if reloaded {
            self.loaded_digest = Some(display::digest(&text));
        }
        if next.document.is_some() {
            self.canvas_status = None;
        }
        self.state = next;
    }

    pub fn canvas(&mut self, input: Canvas, dims: Dims) {
        match input {
            Canvas::Settle => {
                if !self.state.fit_pending {
                    return;
                }
                self.state = events::settle(&self.state, &dims);
            }
            Canvas::Fit => {
                self.state = events::fit(&self.state, &dims);
            }
            Canvas::Camera { cx, cy, zoom } => {
                self.state.zoom = zoom;
                centre_on(&mut self.state, [cx, cy], &dims);
                self.state.fit_pending = false;
            }
        }
    }

    pub(crate) fn mark_fit_pending(&mut self) {
        self.state.fit_pending = true;
    }

    pub fn act(&mut self, action: Action, dims: &Dims) -> Outcome {
        let mut outcome = Outcome::default();
        let state = &self.state;
        self.state = match action {
            Action::Choose(id) => {
                let choice = discussion::choose(state, id.as_ref());
                let mut next = choice.state;
                next.discussion_context = Some(choice.context.clone());
                outcome.context = Some(choice.context);
                next
            }
            Action::Declutter(mode) => match mode.as_ref() {
                Some(mode) => events::set_declutter(state, mode),
                None => events::cycle_declutter(state),
            },
            Action::CloseCard => events::close_detail(state),
            Action::Locate(id) => events::locate(state, &id, dims),
            Action::Drill(id) => events::drill(state, &id),
            Action::Back => events::back(state),
            Action::NamespaceTree => events::show_proposal(state, None),
            Action::Select(hit) => events::select(state, hit.as_ref()),
            Action::OpenCard(hit) => events::open_detail(state, hit.as_ref()),
        };
        outcome
    }

    pub fn back_to(&mut self, target: Option<Value>) -> Result<(), String> {
        let next = events::back_to(&self.state, target.as_ref()).ok_or_else(|| {
            let label = target.as_ref().map_or_else(
                || "null".to_owned(),
                |id| edn::encode(id).unwrap_or_default(),
            );
            format!("no breadcrumb level {label} in this view")
        })?;
        self.state = next;
        Ok(())
    }

    pub fn scroll_card(&mut self, delta: f64, view_h: f64) {
        self.state = detail::scroll_card(&self.state, delta, view_h);
    }

    /// Apply one host command (`{:op :display :path …}` or
    /// `{:op :context …}`) through the shared scene command boundary.
    pub fn apply_command(&mut self, command: &Value) {
        let boundary = display::DisplayBoundary::new(&self.project_root);
        self.apply_with_boundary(command, &boundary);
    }

    pub(crate) fn apply_preloaded_display(
        &mut self,
        command: &Value,
        resolved: &Path,
        text: String,
        doc: Value,
    ) {
        let canonical = display::canonical(resolved).to_string_lossy().into_owned();
        let boundary =
            display::DisplayBoundary::with_preloaded(&self.project_root, canonical, text, doc);
        self.apply_with_boundary(command, &boundary);
    }

    fn apply_with_boundary(&mut self, command: &Value, boundary: &display::DisplayBoundary) {
        let next = document::apply_mail(&self.state, command, boundary);
        let loaded = boundary.loaded_digest();
        if let Some(digest) = &loaded {
            self.loaded_digest = Some(digest.clone());
        }
        let path_changed = next.path != self.state.path;
        self.state = next;
        if let Some(path) = self.state.path.clone() {
            self.diagram = PathBuf::from(path);
        }
        if path_changed || loaded.is_some() {
            self.canvas_status = None;
        }
    }

    pub fn restore(&mut self, snapshot: &Value) {
        if self.state.document.is_none() {
            return;
        }
        self.state = restore_state(&self.state, snapshot);
    }

    pub fn saved_state(&self) -> serde_json::Value {
        let mut saved = state::to_json(&self.state);
        saved["loadedDiagram"] = if self.state.waiting || self.state.document.is_none() {
            serde_json::Value::Null
        } else {
            self.loaded_digest.as_ref().map_or(
                serde_json::Value::Null,
                |digest| serde_json::json!({"version": 1, "sha256": digest}),
            )
        };
        saved
    }

    pub fn state(&self) -> &ViewState {
        &self.state
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn diagram(&self) -> &Path {
        &self.diagram
    }

    /// The canvas status as the code the panel localizes (#45): the empty
    /// canvas waiting for its first display, or the missing diagram file.
    pub fn status_code(&self) -> Option<StatusCode> {
        if self.state.waiting {
            Some(StatusCode::WaitingDisplay)
        } else {
            self.canvas_status.clone()
        }
    }
}

fn centre_on(state: &mut ViewState, [x, y]: [f64; 2], dims: &Dims) {
    state.cam_x = x - dims.window_w / (2.0 * state.zoom);
    state.cam_y = y - dims.window_h / (2.0 * state.zoom);
}

pub fn default_diagram(root: &Path) -> PathBuf {
    let candidates = [
        root.join("diagram.edn"),
        root.join("examples")
            .join(
                root.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
            .with_extension("edn"),
        root.join("examples/uml-viewer.edn"),
    ];
    for candidate in &candidates {
        if candidate.is_file() {
            return candidate.clone();
        }
    }
    if let Ok(entries) = std::fs::read_dir(root.join("examples"))
        && let Some(found) = entries
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "edn"))
    {
        return found;
    }
    candidates[0].clone()
}

#[cfg(test)]
mod canvas_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn camera_updates_in_place_without_changing_unrelated_state() {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "uml-canvas-inplace-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let diagram = dir.join("diagram.edn");
        std::fs::write(
            &diagram,
            r#"{:hierarchical true :title "Wide" :classes [{:id :a} {:id :b} {:id :c}] :edges [{:from :a :to :b} {:from :b :to :c}]}"#,
        )
        .unwrap();

        let mut session = Session::open(dir.clone(), diagram, Start::Fresh).unwrap();
        let dims = Dims {
            window_w: 800.0,
            window_h: 600.0,
            view_w: None,
        };
        let hit = edn::parse("{:kind :class :id :b}").unwrap();
        session.act(Action::OpenCard(Some(hit.clone())), &dims);
        session.scroll_card(1.0, 400.0);
        let before_selected = session.state().selected.clone();
        let before_detail = session.state().detail_id.clone();
        let before_scroll = session.state().detail_scroll;
        let before_revision = session.state().revision;
        let before_focus = session.state().focus.clone();
        let before_scene = session.state().scene.clone();

        session.canvas(
            Canvas::Camera {
                cx: 350.0,
                cy: 225.0,
                zoom: 1.25,
            },
            dims.clone(),
        );
        let s = session.state();
        assert!(!s.fit_pending);
        assert_eq!(1.25, s.zoom);
        assert!((s.cam_x - (350.0 - 800.0 / 2.5)).abs() < 1e-9);
        assert!((s.cam_y - (225.0 - 600.0 / 2.5)).abs() < 1e-9);
        assert_eq!(before_selected, s.selected);
        assert_eq!(before_detail, s.detail_id);
        assert_eq!(before_scroll, s.detail_scroll);
        assert_eq!(before_revision, s.revision);
        assert_eq!(before_focus, s.focus);
        assert_eq!(before_scene, s.scene);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
