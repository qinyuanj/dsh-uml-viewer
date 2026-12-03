use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use edn::Value;
use frame::strings::Lang;
use scene::events::Dims;
use serde_json::{Value as Json, json};

use crate::{Action, Canvas, POLL_INTERVAL, Session, Start, overlays, state, targets};

pub const SCHEMA: &str = "dsh-uml-viewer/resident";
pub const VERSION: i64 = 1;

/// The host caps every event record it reads at this many bytes
/// (`RESIDENT_LINE_MAX_BYTES` in `packages/contracts`). One inbound action line
/// gets the same bound, so a line that never ends stops at the cap instead of
/// growing this process: the asymmetry was the review's finding, the host being
/// trusted is not a reason to buffer without limit.
pub const ACTION_LINE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The actions this version understands, in the order the doc lists them.
pub const ACTIONS: &[&str] = &[
    "open",
    "viewport",
    "camera",
    "display",
    "reload",
    "drill-in",
    "back",
    "namespace-tree",
    "select",
    "search",
    "locate",
    "context",
    "declutter",
    "save",
    "quit",
    "card",
    "open-card",
    "close-card",
    "scroll-card",
    "open-source",
    "quality-target",
    "language",
];

const USAGE: &str = "usage: uml-viewer resident [--project <dir>]";

/// One outbound NDJSON line from the resident.
#[derive(Debug)]
pub enum OutLine {
    Json(Json),
    Raw(Vec<u8>),
}

/// The `resident` role.
pub fn run(args: &[OsString]) -> ExitCode {
    let project = match parse(args) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("uml-viewer resident: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let project = crate::display::canonical(&project);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut stdin = stdin.lock();
        loop {
            let mut bytes = Vec::new();
            let read = (&mut stdin)
                .take(ACTION_LINE_MAX_BYTES as u64 + 1)
                .read_until(b'\n', &mut bytes);
            match read {
                Ok(0) => break,
                Ok(n) if n == ACTION_LINE_MAX_BYTES + 1 && bytes.last() != Some(&b'\n') => {
                    let _ = tx.send(Err(format!(
                        "action line over {ACTION_LINE_MAX_BYTES} bytes; the session was stopped"
                    )));
                    break;
                }
                Ok(_) => {
                    let Ok(text) = String::from_utf8(bytes) else {
                        break;
                    };
                    let line = text
                        .trim_end_matches('\n')
                        .trim_end_matches('\r')
                        .to_string();
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut resident = Resident::new(project);
    let mut emit = |lines: Vec<OutLine>| -> bool {
        lines.iter().all(|line| {
            let written = match line {
                OutLine::Json(json) => writeln!(out, "{json}"),
                OutLine::Raw(bytes) => out.write_all(bytes).and_then(|()| out.write_all(b"\n")),
            };
            written.and_then(|()| out.flush()).is_ok()
        })
    };
    if !emit(vec![OutLine::Json(ready())]) {
        return ExitCode::FAILURE;
    }
    loop {
        let lines = match rx.recv_timeout(POLL_INTERVAL) {
            Ok(Ok(line)) => resident.line(&line),
            Ok(Err(reason)) => {
                let _ = emit(vec![OutLine::Json(error(&Json::Null, reason))]);
                return ExitCode::FAILURE;
            }
            Err(RecvTimeoutError::Timeout) => resident.tick(Instant::now()),
            Err(RecvTimeoutError::Disconnected) => return ExitCode::SUCCESS,
        };
        if !emit(lines) {
            return ExitCode::SUCCESS;
        }
        if resident.quit {
            return ExitCode::SUCCESS;
        }
    }
}

fn parse(args: &[OsString]) -> Result<PathBuf, String> {
    let mut project = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].to_str() {
            Some("--project") => {
                i += 1;
                project = Some(PathBuf::from(
                    args.get(i).ok_or("--project requires a directory")?,
                ));
            }
            _ => return Err(format!("unknown argument {:?}", args[i])),
        }
        i += 1;
    }
    match project {
        Some(project) => Ok(project),
        None => std::env::current_dir().map_err(|e| format!("no working directory: {e}")),
    }
}

/// The first line: who is speaking, and what it understands.
pub fn ready() -> Json {
    json!({
        "event": "ready",
        "schema": SCHEMA,
        "version": VERSION,
        "frameSchema": frame::frame::SCHEMA,
        "frameVersion": frame::frame::VERSION,
        "stateSchema": state::SCHEMA,
        "stateVersion": state::VERSION,
        "actions": ACTIONS,
    })
}

fn event(name: &str, seq: &Json, mut fields: Json) -> Json {
    fields["event"] = json!(name);
    fields["version"] = json!(VERSION);
    fields["seq"] = seq.clone();
    fields
}

fn error(seq: &Json, message: impl Into<String>) -> Json {
    event("error", seq, json!({"message": message.into()}))
}

fn crumbs_json(state: &scene::ViewState) -> Json {
    Json::Array(
        scene::events::breadcrumbs(state)
            .iter()
            .map(|crumb| {
                json!({
                    "id": crumb.id.as_ref().map_or(Json::Null, |id| Json::String(edn_text(id))),
                    "name": crumb.name,
                })
            })
            .collect(),
    )
}

fn proposals_json(state: &scene::ViewState) -> Json {
    Json::Array(
        frame::discussion::proposals(state)
            .iter()
            .map(|p| json!({"id": edn_text(&p.id), "name": p.name}))
            .collect(),
    )
}

struct Pending {
    diagram: PathBuf,
    snapshot: Value,
    state: Json,
}

/// The protocol state: the session once opened, the client viewport and the
/// language the panel last passed. The language belongs to the resident, not
/// to the session: DSH has one language for every panel, and a saved view
/// never records it.
pub struct Resident {
    project: PathBuf,
    session: Option<Session>,
    pending: Option<Pending>,
    width: f64,
    height: f64,
    viewport_received: bool,
    settled_on_real_viewport: bool,
    user_moved_camera: bool,
    language: Lang,
    quit: bool,
}

impl Resident {
    pub fn new(project: PathBuf) -> Resident {
        Resident {
            project,
            session: None,
            pending: None,
            width: frame::cli::DEFAULT_WIDTH,
            height: frame::cli::DEFAULT_HEIGHT,
            viewport_received: false,
            settled_on_real_viewport: false,
            user_moved_camera: false,
            language: Lang::default(),
            quit: false,
        }
    }

    fn dims(&self) -> Dims {
        Dims {
            window_w: self.width,
            window_h: self.height,
            ..Dims::default()
        }
    }

    fn frame(&mut self, seq: &Json) -> Json {
        let dims = self.dims();
        let Some(session) = self.session.as_mut() else {
            return error(seq, "no session: send open first");
        };
        let was_pending = session.state().fit_pending;
        session.canvas(Canvas::Settle, dims);
        if was_pending && !session.state().waiting && session.state().document.is_some() {
            self.settled_on_real_viewport = self.viewport_received;
            self.user_moved_camera = false;
        }
        let built = frame::frame::build(session.state(), self.width, self.height, self.language);
        let frame = built.to_json_with_hover(&session.state().scene);
        event("frame", seq, json!({"frame": frame}))
    }

    /// A poll without input: a hot reload answers with an unprompted frame.
    pub fn tick(&mut self, at: Instant) -> Vec<OutLine> {
        let reloaded = self.session.as_mut().is_some_and(|s| s.tick(at));
        if reloaded {
            vec![OutLine::Json(self.frame(&Json::Null))]
        } else {
            Vec::new()
        }
    }

    /// Handle one input line.
    pub fn line(&mut self, line: &str) -> Vec<OutLine> {
        if line.trim().is_empty() {
            return Vec::new();
        }
        let action: Json = match serde_json::from_str(line) {
            Ok(action @ Json::Object(_)) => action,
            Ok(_) => {
                return vec![OutLine::Json(error(
                    &Json::Null,
                    "an action is a JSON object",
                ))];
            }
            Err(e) => return vec![OutLine::Json(error(&Json::Null, format!("not JSON: {e}")))],
        };
        let seq = action.get("seq").cloned().unwrap_or(Json::Null);
        if action.get("version").and_then(Json::as_i64) != Some(VERSION) {
            return vec![OutLine::Json(error(
                &seq,
                format!("version must be {VERSION}"),
            ))];
        }
        let Some(name) = action.get("action").and_then(Json::as_str) else {
            return vec![OutLine::Json(error(&seq, "missing action"))];
        };
        match self.handle(name, &action, &seq) {
            Ok(lines) => lines,
            Err(message) => vec![OutLine::Json(error(&seq, message))],
        }
    }

    fn session(&mut self) -> Result<&mut Session, String> {
        self.session
            .as_mut()
            .ok_or_else(|| "no session: send open first".to_owned())
    }

    fn handle(&mut self, name: &str, action: &Json, seq: &Json) -> Result<Vec<OutLine>, String> {
        let dims = self.dims();
        match name {
            "open" => {
                if action.get("language").is_some_and(|l| !l.is_null()) {
                    self.language = Lang::from_tag(text(action, "language")?);
                }
                let has_viewport = action.get("viewport").is_some_and(|v| !v.is_null());
                let (width, height) = self.viewport(action)?;
                self.open(action)?;
                self.width = width;
                self.height = height;
                self.viewport_received = has_viewport;
                let state = self.session.as_ref().unwrap().state();
                if !state.fit_pending && !state.waiting && state.document.is_some() {
                    self.settled_on_real_viewport = true;
                    self.user_moved_camera = true;
                } else {
                    self.settled_on_real_viewport = false;
                    self.user_moved_camera = false;
                }
            }
            "viewport" => {
                let has_viewport = action.get("viewport").is_some_and(|v| !v.is_null());
                let (width, height) = self.viewport(action)?;
                self.session()?;
                self.width = width;
                self.height = height;
                if has_viewport {
                    self.viewport_received = true;
                }
                let settled = self.settled_on_real_viewport;
                let user_moved = self.user_moved_camera;
                let session = self.session()?;
                let has_diagram = !session.state().waiting && session.state().document.is_some();
                if has_viewport && has_diagram && !settled && !user_moved {
                    session.mark_fit_pending();
                }
                if !session.state().fit_pending {
                    return Ok(vec![OutLine::Json(event("ack", seq, json!({})))]);
                }
            }
            "camera" => {
                let camera = |key: &str| {
                    action
                        .get(key)
                        .and_then(Json::as_f64)
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| format!("camera needs a number {key}"))
                };
                let (x, y, zoom) = (camera("x")?, camera("y")?, camera("zoom")?);
                if zoom <= 0.0 {
                    return Err("camera zoom must be positive".into());
                }
                let (cx, cy) = (
                    x + dims.window_w / (2.0 * zoom),
                    y + dims.window_h / (2.0 * zoom),
                );
                self.session()?
                    .canvas(Canvas::Camera { cx, cy, zoom }, dims);
                self.user_moved_camera = true;
                return Ok(vec![OutLine::Json(event("ack", seq, json!({})))]);
            }
            "display" => {
                let path = text(action, "path")?;
                self.session()?;
                let resolved = resolve(&self.project, path);
                let text = std::fs::read_to_string(&resolved)
                    .map_err(|e| format!("cannot display {}: {e}", resolved.display()))?;
                let doc = scene::ir::read_document(&text)
                    .map_err(|e| format!("cannot display {}: {e}", resolved.display()))?;
                let mut command = Value::Map(vec![]);
                command.assoc(Value::keyword("op"), Value::keyword("display"));
                command.assoc(Value::keyword("path"), Value::String(path.to_owned()));
                let pending = self.pending.take();
                let session = self.session()?;
                session.apply_preloaded_display(&command, &resolved, text, doc);
                if let Some(pending) = pending
                    && crate::display::canonical(session.diagram()) == pending.diagram
                    && same_loaded_diagram(&pending.state, session)
                {
                    session.restore(&pending.snapshot);
                    self.settled_on_real_viewport = true;
                    self.user_moved_camera = true;
                }
            }
            "reload" => {
                let session = self.session()?;
                session.refresh();
                session.tick(Instant::now());
            }
            "drill-in" => {
                let session = self.session()?;
                let target = match action.get("at") {
                    Some(at) if !at.is_null() => {
                        let hit = hit_at(session, at)?;
                        scene::events::layer_id(hit.as_ref())
                    }
                    _ => Some(edn_field(action, "id")?),
                };
                if let Some(id) = target {
                    session.act(Action::Drill(id), &dims);
                }
            }
            "back" => {
                let session = self.session()?;
                match action.get("target") {
                    None => {
                        session.act(Action::Back, &dims);
                    }
                    Some(Json::Null) => session.back_to(None)?,
                    Some(Json::String(_)) => {
                        session.back_to(Some(edn_field(action, "target")?))?;
                    }
                    Some(other) => {
                        return Err(format!(
                            "target must be a breadcrumb id or null, not {other}"
                        ));
                    }
                }
            }
            "namespace-tree" => {
                self.session()?.act(Action::NamespaceTree, &dims);
            }
            "select" => {
                let session = self.session()?;
                let hit = match action.get("at") {
                    None => return Err("select needs at (a world point, or null)".into()),
                    Some(Json::Null) => None,
                    Some(at) => hit_at(session, at)?,
                };
                session.act(Action::Select(hit), &dims);
            }
            "search" => {
                let query = text(action, "query")?;
                let state = self.session()?.state();
                let results = state
                    .document
                    .as_ref()
                    .map(|doc| scene::search::search_in(doc, &state.extra, query))
                    .unwrap_or_default();
                let results: Vec<Json> = results
                    .iter()
                    .map(|m| {
                        json!({"id": edn_text(&m.id), "name": m.name, "ns": m.ns,
                               "label": m.label})
                    })
                    .collect();
                return Ok(vec![OutLine::Json(event(
                    "search",
                    seq,
                    json!({"query": query, "results": results}),
                ))]);
            }
            "locate" => {
                let id = edn_field(action, "id")?;
                self.session()?.act(Action::Locate(id), &dims);
                self.user_moved_camera = true;
            }
            "context" => {
                let id = match action.get("proposalId") {
                    None => return Err("context needs proposalId (an EDN id, or null)".into()),
                    Some(Json::Null) => None,
                    Some(_) => Some(edn_field(action, "proposalId")?),
                };
                if let Some(id) = &id {
                    let session = self.session()?;
                    if !frame::discussion::proposals(session.state())
                        .iter()
                        .any(|proposal| &proposal.id == id)
                    {
                        return Err(format!("unknown proposal {}", edn_text(id)));
                    }
                }
                let outcome = self.session()?.act(Action::Choose(id), &dims);
                let context = outcome
                    .context
                    .as_ref()
                    .map_or(Json::Null, state::context_json);
                return Ok(vec![
                    OutLine::Json(event("context", seq, json!({"context": context}))),
                    OutLine::Json(self.frame(seq)),
                ]);
            }
            "declutter" => {
                let mode = match action.get("mode") {
                    None => None,
                    Some(Json::String(name)) => Some(Value::keyword(name)),
                    Some(other) => {
                        return Err(format!("mode must be a declutter mode, not {other}"));
                    }
                };
                if let Some(mode) = &mode {
                    let known = scene::events::declutter_modes();
                    if !known.iter().any(|name| name == mode) {
                        let names: Vec<String> = known
                            .iter()
                            .filter_map(|name| edn::record::local_name(name).map(str::to_owned))
                            .collect();
                        return Err(format!(
                            "unknown declutter mode {}; expected one of {}",
                            edn::record::local_name(mode).unwrap_or_default(),
                            names.join(", ")
                        ));
                    }
                }
                self.session()?.act(Action::Declutter(mode), &dims);
            }
            "save" => {
                let pending = self.pending.as_ref().map(|pending| pending.state.clone());
                let session = self.session()?;
                let saved = pending.unwrap_or_else(|| session.saved_state());
                return Ok(vec![OutLine::Json(event(
                    "state",
                    seq,
                    json!({
                        "state": saved,
                        "breadcrumbs": crumbs_json(session.state()),
                        "status": session.status_code().map_or(Json::Null, |code| code.to_json()),
                        "proposals": proposals_json(session.state()),
                    }),
                ))]);
            }
            "quit" => {
                self.quit = true;
                return Ok(vec![OutLine::Json(event("ack", seq, json!({})))]);
            }
            "card" => {
                let width = optional_number(action, "width")?;
                let view_height = optional_number(action, "viewHeight")?;
                let language = self.language;
                let card = overlays::card_json(self.session()?, width, view_height, language);
                return Ok(vec![OutLine::Json(event(
                    "card",
                    seq,
                    json!({"card": card}),
                ))]);
            }
            "open-card" => {
                let session = self.session()?;
                let hit = match action.get("at") {
                    Some(at) if !at.is_null() => hit_at(session, at)?,
                    _ => {
                        let mut hit = Value::Map(vec![]);
                        hit.assoc(Value::keyword("kind"), Value::keyword("class"));
                        hit.assoc(Value::keyword("id"), edn_field(action, "id")?);
                        Some(hit)
                    }
                };
                match hit {
                    Some(hit) => match scene::events::layer_id(Some(&hit)) {
                        Some(layer) => {
                            session.act(Action::Drill(layer), &dims);
                        }
                        None => {
                            session.act(Action::OpenCard(Some(hit)), &dims);
                        }
                    },
                    None => {
                        session.act(Action::OpenCard(None), &dims);
                    }
                }
            }
            "close-card" => {
                self.session()?.act(Action::CloseCard, &dims);
            }
            "scroll-card" => {
                let delta = required_number(action, "delta")?;
                let view_h = required_number(action, "viewHeight")?;
                self.session()?.scroll_card(delta, view_h);
            }
            "open-source" => {
                let id = edn_field(action, "id")?;
                let member = match action.get("member") {
                    None | Some(Json::Null) => None,
                    Some(Json::String(name)) if name.is_empty() => None,
                    Some(Json::String(name)) => Some(name.as_str()),
                    Some(other) => return Err(format!("member must be a string, not {other}")),
                };
                let language = self.language;
                let payload = overlays::source_payload(self.session()?, &id, member, language)?;
                let raw = overlays::serialize_source_event(
                    VERSION,
                    seq,
                    &payload,
                    overlays::SOURCE_MAX_EVENT_BYTES,
                )?;
                return Ok(vec![OutLine::Raw(raw)]);
            }
            "quality-target" => {
                let id = edn_field(action, "id")?;
                let target = targets::quality_target_json(self.session()?, &id)?;
                return Ok(vec![OutLine::Json(event(
                    "quality-target",
                    seq,
                    json!({"target": target}),
                ))]);
            }
            "language" => {
                self.language = Lang::from_tag(text(action, "language")?);
                if self.session.is_none() {
                    return Ok(vec![OutLine::Json(event("ack", seq, json!({})))]);
                }
            }
            other => return Err(format!("unknown action {other}")),
        }
        Ok(vec![OutLine::Json(self.frame(seq))])
    }

    fn viewport(&self, action: &Json) -> Result<(f64, f64), String> {
        let Some(viewport) = action.get("viewport").filter(|v| !v.is_null()) else {
            return Ok((self.width, self.height));
        };
        let side = |key: &str| {
            viewport
                .get(key)
                .and_then(Json::as_f64)
                .filter(|n| n.is_finite() && *n > 0.0)
                .ok_or_else(|| format!("viewport {key} must be a positive number"))
        };
        Ok((side("width")?, side("height")?))
    }

    fn open(&mut self, action: &Json) -> Result<(), String> {
        let saved = action.get("state").filter(|s| !s.is_null());
        let snapshot = saved.map(state::snapshot).transpose()?;
        let named = match action.get("diagram") {
            None | Some(Json::Null) => None,
            Some(Json::String(path)) => Some(path.clone()),
            Some(other) => return Err(format!("diagram must be a path, not {other}")),
        };
        let diagram = named
            .or_else(|| saved.and_then(state::diagram))
            .map(|p| resolve(&self.project, &p))
            .unwrap_or_else(|| crate::default_diagram(&self.project));
        let diagram = crate::display::canonical(&diagram);
        let waiting = action.get("waiting").and_then(Json::as_bool) == Some(true);
        let displayed = saved.and_then(state::diagram).is_some();
        let mut pending = None;
        let start = match snapshot {
            Some(snapshot) if waiting && displayed && !diagram.is_file() => {
                pending = Some(Pending {
                    diagram: diagram.clone(),
                    snapshot,
                    state: saved.cloned().unwrap_or(Json::Null),
                });
                Start::Waiting
            }
            Some(snapshot) if !waiting || displayed => Start::Restore(Some(snapshot)),
            _ if waiting => Start::Waiting,
            _ => Start::Fresh,
        };
        let mut session = Session::open(self.project.clone(), diagram.clone(), start)?;
        if displayed
            && pending.is_none()
            && !saved.is_some_and(|s| same_loaded_diagram(s, &session))
        {
            session = Session::open(self.project.clone(), diagram, Start::Waiting)?;
        }
        self.session = Some(session);
        self.pending = pending;
        Ok(())
    }
}

fn same_loaded_diagram(saved: &Json, session: &Session) -> bool {
    let loaded = session.saved_state();
    saved.get("loadedDiagram").is_some_and(|fingerprint| {
        fingerprint.get("version").and_then(Json::as_i64) == Some(1)
            && fingerprint.get("sha256").and_then(Json::as_str).is_some()
            && Some(fingerprint) == loaded.get("loadedDiagram")
    })
}

fn resolve(project: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        project.join(path)
    }
}

fn optional_number(action: &Json, key: &str) -> Result<Option<f64>, String> {
    match action.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number")),
    }
}

fn required_number(action: &Json, key: &str) -> Result<f64, String> {
    optional_number(action, key)?.ok_or_else(|| format!("{key} must be a number"))
}

fn text<'a>(action: &'a Json, key: &str) -> Result<&'a str, String> {
    action
        .get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| format!("{key} must be a string"))
}

fn edn_text(value: &Value) -> String {
    edn::encode(value).unwrap_or_default()
}

fn edn_field(action: &Json, key: &str) -> Result<Value, String> {
    edn::parse(text(action, key)?).map_err(|e| format!("{key}: {e}"))
}

fn hit_at(session: &Session, at: &Json) -> Result<Option<Value>, String> {
    let point = at
        .as_array()
        .filter(|p| p.len() == 2)
        .and_then(|p| Some((p[0].as_f64()?, p[1].as_f64()?)))
        .ok_or("at must be a world point [x, y]")?;
    Ok(scene::hit::at(&session.state().scene, point.0, point.1))
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn ask(resident: &mut Resident, mut action: Json) -> Json {
        action["version"] = json!(1);
        let lines = resident.line(&action.to_string());
        assert_eq!(1, lines.len(), "{lines:?}");
        let value = match &lines[0] {
            OutLine::Json(v) => v.clone(),
            OutLine::Raw(b) => serde_json::from_slice(b).unwrap(),
        };
        assert_ne!(json!("error"), value["event"], "{value:?}");
        value
    }

    #[test]
    fn replacing_ir_between_load_and_save_never_labels_the_old_view_with_new_bytes() {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "uml-loaded-fingerprint-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let diagram = directory.join("diagram.edn");
        let a = "{:title \"A\"}";
        let b = "{:title \"B\"}";
        std::fs::write(&diagram, a).unwrap();
        let mut resident = Resident::new(directory.clone());
        ask(&mut resident, json!({"action": "open", "waiting": true}));
        ask(
            &mut resident,
            json!({"action": "display", "path": "diagram.edn"}),
        );
        std::fs::write(&diagram, b).unwrap();
        ask(
            &mut resident,
            json!({"action": "camera", "x": 12, "y": 34, "zoom": 0.6}),
        );
        let saved = ask(&mut resident, json!({"action": "save"}))["state"].clone();
        assert_eq!(
            json!({"version": 1, "sha256": crate::display::digest(a)}),
            saved["loadedDiagram"]
        );
        assert_eq!(json!({"x": 12.0, "y": 34.0, "zoom": 0.6}), saved["camera"]);
        ask(&mut resident, json!({"action": "quit"}));
        let mut reopened = Resident::new(directory.clone());
        let changed = ask(
            &mut reopened,
            json!({"action": "open", "waiting": true, "state": saved}),
        );
        assert_eq!(json!(true), changed["frame"]["waiting"]);
        std::fs::write(&diagram, a).unwrap();
        let same = ask(
            &mut reopened,
            json!({"action": "open", "waiting": true, "state": saved}),
        );
        assert_eq!(json!(false), same["frame"]["waiting"]);
        let again = ask(&mut reopened, json!({"action": "save"}));
        assert_eq!(saved, again["state"]);
        let mut legacy = saved;
        legacy.as_object_mut().unwrap().remove("loadedDiagram");
        let old = ask(
            &mut reopened,
            json!({"action": "open", "waiting": true, "state": legacy}),
        );
        assert_eq!(json!(true), old["frame"]["waiting"]);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn viewport_settles_initial_camera_once_on_real_viewport_then_returns_ack() {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "uml-viewport-ack-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let diagram = directory.join("diagram.edn");
        // Wide multi-class chain that overflows a narrow sidebar at zoom 1.0.
        let wide_ir = r#"{:hierarchical true :title "Wide" :classes [
            {:id :c1 :name "EntryRootModuleWithLongName"}
            {:id :c2 :name "SecondModuleWithLongName"}
            {:id :c3 :name "ThirdModuleWithLongName"}
            {:id :c4 :name "FourthModuleWithLongName"}
            {:id :c5 :name "FifthModuleWithLongName"}
            {:id :c6 :name "SixthModuleWithLongName"}
        ] :edges [
            {:from :c1 :to :c2} {:from :c2 :to :c3}
            {:from :c3 :to :c4} {:from :c4 :to :c5} {:from :c5 :to :c6}
        ]}"#;
        std::fs::write(&diagram, wide_ir).unwrap();

        // 1. Host opens waiting without viewport, then displays diagram, then client sends viewport.
        let mut resident = Resident::new(directory.clone());
        let opened = ask(&mut resident, json!({"action": "open", "waiting": true}));
        assert_eq!(json!("frame"), opened["event"]);
        let displayed = ask(
            &mut resident,
            json!({"action": "display", "path": "diagram.edn"}),
        );
        assert_eq!(json!("frame"), displayed["event"]);
        assert_eq!(
            json!(frame::cli::DEFAULT_WIDTH),
            displayed["frame"]["viewport"]["width"]
        );

        // First real panel viewport re-settles initial camera against the real narrow sidebar!
        let first_vp = ask(
            &mut resident,
            json!({"action": "viewport", "viewport": {"width": 540, "height": 780}}),
        );
        assert_eq!(json!("frame"), first_vp["event"]);
        assert_eq!(json!(540.0), first_vp["frame"]["viewport"]["width"]);
        assert_eq!(json!(780.0), first_vp["frame"]["viewport"]["height"]);
        let zoom = first_vp["frame"]["camera"]["zoom"].as_f64().unwrap();
        assert!(
            zoom >= scene::events::MIN_READABLE_ZOOM,
            "initial camera zoom {zoom} must meet readable floor"
        );

        // Subsequent viewport resizes return lightweight ack instead of rebuilding frame JSON.
        let second_vp = ask(
            &mut resident,
            json!({"action": "viewport", "viewport": {"width": 480, "height": 720}}),
        );
        assert_eq!(json!("ack"), second_vp["event"]);

        // 2. Restored session preserves saved camera and returns ack on first viewport.
        ask(
            &mut resident,
            json!({"action": "camera", "x": 15, "y": 25, "zoom": 0.55}),
        );
        let saved = ask(&mut resident, json!({"action": "save"}))["state"].clone();
        let mut reopened = Resident::new(directory.clone());
        let restored = ask(
            &mut reopened,
            json!({"action": "open", "waiting": true, "state": saved}),
        );
        assert_eq!(json!("frame"), restored["event"]);
        let vp_after_restore = ask(
            &mut reopened,
            json!({"action": "viewport", "viewport": {"width": 540, "height": 780}}),
        );
        assert_eq!(json!("ack"), vp_after_restore["event"]);
        let saved_after = ask(&mut reopened, json!({"action": "save"}))["state"].clone();
        assert_eq!(
            json!({"x": 15.0, "y": 25.0, "zoom": 0.55}),
            saved_after["camera"]
        );

        // 3. Explicit user camera move before first viewport is preserved and viewport returns ack.
        let mut moved = Resident::new(directory.clone());
        ask(&mut moved, json!({"action": "open", "waiting": true}));
        ask(
            &mut moved,
            json!({"action": "display", "path": "diagram.edn"}),
        );
        ask(
            &mut moved,
            json!({"action": "camera", "x": 90, "y": 45, "zoom": 0.9}),
        );
        let vp_after_move = ask(
            &mut moved,
            json!({"action": "viewport", "viewport": {"width": 540, "height": 780}}),
        );
        assert_eq!(json!("ack"), vp_after_move["event"]);
        let saved_moved = ask(&mut moved, json!({"action": "save"}))["state"].clone();
        assert_eq!(
            json!({"x": 90.0, "y": 45.0, "zoom": 0.9}),
            saved_moved["camera"]
        );

        std::fs::remove_dir_all(directory).unwrap();
    }
}
