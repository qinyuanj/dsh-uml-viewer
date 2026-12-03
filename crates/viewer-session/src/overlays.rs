use edn::Value;
use edn::record::{get, local_name};
use serde_json::{Value as Json, json};

use frame::frame::role_json;
use frame::strings::Lang;
use frame::{detail, source};

use crate::Session;

/// Whole source file, in bytes; the read stops one byte past it.
pub const SOURCE_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Rows in one source (a trailing newline counts its empty last row).
pub const SOURCE_MAX_ROWS: usize = 200_000;
/// One serialized `source` event line, newline excluded (safely under
/// `ACTION_LINE_MAX_BYTES` / `RESIDENT_LINE_MAX_BYTES` = 16 MiB).
pub const SOURCE_MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;
/// `file` and `title`, in UTF-8 bytes.
pub const SOURCE_MAX_PATH_BYTES: usize = 4096;
/// `lang`, in UTF-8 bytes.
pub const SOURCE_MAX_LANG_BYTES: usize = 64;

/// Typed source payload sent in the `source` resident event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcePayload {
    pub file: String,
    pub title: String,
    pub line: Option<usize>,
    pub lang: String,
    pub text: String,
}

fn too_large(what: &str, detail: String) -> String {
    format!("source too large to open: {what} {detail}; it is not truncated")
}

fn read_bounded(path: &std::path::Path, max: u64) -> Result<Option<String>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| format!("cannot read source: {e}"))?;
    let size = file
        .metadata()
        .map_err(|e| format!("cannot read source: {e}"))?
        .len();
    let refuse = |size: u64| too_large("file", format!("has {size} bytes; the limit is {max}"));
    if size > max {
        return Err(refuse(size));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read source: {e}"))?;
    if bytes.len() as u64 > max {
        return Err(refuse(bytes.len() as u64));
    }
    Ok(String::from_utf8(bytes).ok())
}

fn check_body(body: &str) -> Result<(), String> {
    let rows = body.bytes().filter(|b| *b == b'\n').count() + 1;
    if rows > SOURCE_MAX_ROWS {
        return Err(too_large(
            "file",
            format!("has {rows} rows; the limit is {SOURCE_MAX_ROWS}"),
        ));
    }
    Ok(())
}

struct BoundedVec {
    buf: Vec<u8>,
    max: usize,
}

impl std::io::Write for BoundedVec {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len().saturating_add(data.len()) > self.max {
            return Err(std::io::Error::other("over budget"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Serialize a `source` resident event in a single pass into a bounded byte
/// buffer without constructing intermediate `serde_json::Value` trees.
pub fn serialize_source_event(
    version: i64,
    seq: &Json,
    payload: &SourcePayload,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let initial = payload.text.len().saturating_add(256).min(max_bytes);
    let mut w = BoundedVec {
        buf: Vec::with_capacity(initial),
        max: max_bytes,
    };
    let over = || too_large("event", format!("serializes over {max_bytes} bytes"));
    let write_all = |w: &mut BoundedVec| -> Result<(), ()> {
        write!(w, r#"{{"version":{version},"seq":"#).map_err(|_| ())?;
        serde_json::to_writer(&mut *w, seq).map_err(|_| ())?;
        w.write_all(br#","event":"source","source":{"file":"#)
            .map_err(|_| ())?;
        serde_json::to_writer(&mut *w, &payload.file).map_err(|_| ())?;
        w.write_all(br#","title":"#).map_err(|_| ())?;
        serde_json::to_writer(&mut *w, &payload.title).map_err(|_| ())?;
        w.write_all(br#","line":"#).map_err(|_| ())?;
        serde_json::to_writer(&mut *w, &payload.line).map_err(|_| ())?;
        w.write_all(br#","lang":"#).map_err(|_| ())?;
        serde_json::to_writer(&mut *w, &payload.lang).map_err(|_| ())?;
        w.write_all(br#","text":"#).map_err(|_| ())?;
        serde_json::to_writer(&mut *w, &payload.text).map_err(|_| ())?;
        w.write_all(b"}}").map_err(|_| ())
    };
    write_all(&mut w).map_err(|()| over())?;
    Ok(w.buf)
}

struct Budget {
    left: usize,
}

impl std::io::Write for Budget {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.left {
            self.left = 0;
            return Err(std::io::Error::other("over budget"));
        }
        self.left -= buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn serializes_within(value: &Json, max: usize) -> bool {
    serde_json::to_writer(Budget { left: max }, value).is_ok()
}

fn check_text(what: &str, text: &str, max: usize) -> Result<(), String> {
    if text.len() > max {
        return Err(too_large(
            what,
            format!("has {} bytes; the limit is {max}", text.len()),
        ));
    }
    Ok(())
}

fn edn_text(value: &Value) -> String {
    edn::encode(value).unwrap_or_default()
}

fn optional_id(id: Option<&Value>) -> Json {
    id.map_or(Json::Null, |id| json!(edn_text(id)))
}

fn cell_json(cell: &detail::Cell) -> Json {
    json!({
        "id": cell.id, "text": cell.text, "left": cell.left, "right": cell.right,
        "center": cell.center, "color": role_json(cell.color), "tip": cell.tip,
    })
}

fn bar_json(bar: &detail::Bar) -> Json {
    json!({
        "id": bar.id, "left": bar.left, "right": bar.right,
        "fraction": bar.fraction, "color": role_json(bar.color),
    })
}

fn item_json(item: &detail::Item) -> Json {
    json!({
        "kind": item.kind, "y": item.y, "h": item.h, "text": item.text,
        "color": role_json(item.color), "titleFont": item.title_font, "x": item.x,
        "clipRight": item.clip_right,
        "cells": item.cells.iter().map(cell_json).collect::<Vec<_>>(),
        "bars": item.bars.iter().map(bar_json).collect::<Vec<_>>(),
        "stripe": item.stripe,
        "swatch": item.swatch.map(role_json),
        "clickable": item.clickable, "module": item.module,
        "opName": item.op_name, "rel": optional_id(item.rel.as_ref()),
    })
}

/// The open class card as the native paint plan: rows with their cells, bars,
/// swatches and roles in content space, plus the scroll model. `width` is the
/// card's content width in points (the native default is 624, floor 560) and
/// `viewHeight` the card viewport the scroll clamps against. The rows are
/// worded in `language` (#44). With no class card open — none was opened, or
/// its class is not in the shown diagram — the answer is `null` (#47).
pub fn card_json(
    session: &Session,
    width: Option<f64>,
    view_height: Option<f64>,
    language: Lang,
) -> Json {
    let state = session.state();
    let Some(id) = state.detail_id.clone() else {
        return Json::Null;
    };
    let Some(model) = detail::for_state(state, &id) else {
        return Json::Null;
    };
    let rows = detail::rows(&model, language);
    let items = detail::view(&rows, width, language);
    let view_h = view_height.filter(|h| *h > 0.0).unwrap_or(detail::HEIGHT);
    let max_scroll = detail::max_scroll(&rows, view_h);
    let title = get(&model.class, "name")
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => local_name(other).unwrap_or_default().to_owned(),
        })
        .or(model.ns.clone())
        .unwrap_or_default();
    json!({
        "id": edn_text(&id),
        "title": title,
        "contentHeight": detail::content_h(&rows),
        "viewHeight": view_h,
        "scroll": state.detail_scroll.clamp(0.0, max_scroll),
        "maxScroll": max_scroll,
        "items": items.iter().map(item_json).collect::<Vec<_>>(),
    })
}

/// Open a source window on the class's module (`member` None) or on one
/// member's declaration line. The file is read from the session project by
/// `frame::source`, which owns the per-language declaration patterns. A
/// source that cannot be opened says so in `language`.
pub fn source_payload(
    session: &Session,
    id: &Value,
    member: Option<&str>,
    language: Lang,
) -> Result<SourcePayload, String> {
    let state = session.state();
    let model = detail::for_state(state, id).ok_or_else(|| format!("no class {}", edn_text(id)))?;
    let ident = detail::member_ident(&model, member);
    let project = std::fs::canonicalize(session.project_root())
        .map_err(|e| format!("cannot resolve source project: {e}"))?;
    let file = model.file.as_deref().ok_or("class has no source file")?;
    let candidate = session.project_root().join(file);
    project_source(&project, &candidate)?;
    let root = session.project_root().to_string_lossy().into_owned();
    let refused: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
    let files = source::Files {
        root: Some(root),
        read: &|path| {
            let path = project_source(&project, std::path::Path::new(path)).ok()?;
            let checked = read_bounded(&path, SOURCE_MAX_FILE_BYTES).and_then(|body| match body {
                Some(body) => check_body(&body).map(|()| Some(body)),
                None => Ok(None),
            });
            match checked {
                Ok(body) => body,
                Err(reason) => {
                    refused.borrow_mut().get_or_insert(reason);
                    None
                }
            }
        },
        is_file: &|path| {
            project_source(&project, std::path::Path::new(path)).is_ok_and(|p| p.is_file())
        },
    };
    let opened = source::member_source(&ident, &files);
    if let Some(reason) = refused.borrow_mut().take() {
        return Err(reason);
    }
    let opened = opened.ok_or_else(|| {
        language
            .text()
            .source_not_opened
            .replace("%s", &opened_title(member, &model))
    })?;
    let lang = opened.lang.unwrap_or_default();
    check_text("file path", &opened.file, SOURCE_MAX_PATH_BYTES)?;
    check_text("title", &opened.title, SOURCE_MAX_PATH_BYTES)?;
    check_text("language", &lang, SOURCE_MAX_LANG_BYTES)?;
    Ok(SourcePayload {
        file: opened.file,
        title: opened.title,
        line: opened.line,
        lang,
        text: opened.body,
    })
}

pub(crate) fn project_source(
    project: &std::path::Path,
    candidate: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    if candidate
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err("source path must stay inside the session project".into());
    }
    let resolved = std::fs::canonicalize(candidate)
        .map_err(|e| format!("cannot resolve source {}: {e}", candidate.display()))?;
    if !resolved.starts_with(project) {
        return Err("source path must stay inside the session project".into());
    }
    Ok(resolved)
}

fn opened_title(member: Option<&str>, model: &detail::Model) -> String {
    let base = model.file.clone().or(model.ns.clone()).unwrap_or_default();
    match member {
        Some(name) => format!("{base}/{name}"),
        None => base,
    }
}

#[cfg(test)]
mod source_bound_tests {
    use super::*;

    #[test]
    fn source_limits_bounds_and_tokens() {
        let dir = std::env::temp_dir().join(format!("uml-src-bounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.rs");
        std::fs::write(&ok, [b'a'; 64]).unwrap();
        assert_eq!(read_bounded(&ok, 64).unwrap().unwrap().len(), 64);
        assert!(read_bounded(&ok, 63).is_err());
        let bad = dir.join("latin1.rs");
        std::fs::write(&bad, [b'a', 0xff, b'b']).unwrap();
        assert_eq!(read_bounded(&bad, 64).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);

        assert!(check_body(&"\n".repeat(SOURCE_MAX_ROWS - 1)).is_ok());
        assert!(check_body(&"\n".repeat(SOURCE_MAX_ROWS)).is_err());
        // Minified 50,000-char single line is accepted (client handles soft line truncation).
        assert!(check_body(&"x".repeat(50_000)).is_ok());

        let payload = SourcePayload {
            file: "src/order.rs".into(),
            title: "src/order.rs:2".into(),
            line: Some(2),
            lang: "rust".into(),
            text: "fn a() {}\n\tpub fn b() {}\n".into(),
        };
        let bytes = serialize_source_event(1, &json!(9), &payload, SOURCE_MAX_EVENT_BYTES).unwrap();
        let parsed: Json = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["version"], json!(1));
        assert_eq!(parsed["seq"], json!(9));
        assert_eq!(parsed["event"], json!("source"));
        assert_eq!(parsed["source"]["file"], json!("src/order.rs"));
        assert_eq!(parsed["source"]["title"], json!("src/order.rs:2"));
        assert_eq!(parsed["source"]["line"], json!(2));
        assert_eq!(parsed["source"]["lang"], json!("rust"));
        assert_eq!(parsed["source"]["text"], json!(payload.text));
        assert!(parsed["source"].get("rows").is_none());

        let exact = bytes.len();
        assert!(serialize_source_event(1, &json!(9), &payload, exact).is_ok());
        assert!(serialize_source_event(1, &json!(9), &payload, exact - 1).is_err());

        let val = json!({"text": "x".repeat(100)});
        let val_exact = serde_json::to_vec(&val).unwrap().len();
        assert!(serializes_within(&val, val_exact) && !serializes_within(&val, val_exact - 1));
        assert!(
            check_text(
                "title",
                &"t".repeat(SOURCE_MAX_PATH_BYTES + 1),
                SOURCE_MAX_PATH_BYTES
            )
            .is_err()
        );
    }
}
