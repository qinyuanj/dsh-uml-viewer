use edn::Value;
use edn::record::{get, record};

use crate::value::id_name;

pub mod lua;
pub mod python;
pub mod rust;
pub mod typescript;

pub struct SourceFile {
    pub path: String,
    pub source: Vec<u8>,
}

pub trait Scanner {
    fn accepts(&self, relative: &str, opts: &Value) -> bool;
    fn accepts_directory(&self, relative: &str, opts: &Value) -> bool {
        let _ = (relative, opts);
        true
    }
    fn metadata_paths(&self, root: &str) -> Vec<String> {
        let _ = root;
        Vec::new()
    }
    fn scan(
        &self,
        root: &str,
        opts: &Value,
        files: &[SourceFile],
        cwd: &str,
    ) -> Result<Value, String>;
}

pub(crate) fn ident(c: Option<u8>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(crate) fn in_hole(holes: &[(usize, usize)], i: usize) -> bool {
    holes.iter().any(|&(a, b)| i >= a && i < b)
}

pub(crate) fn strip_spaces(s: &[u8]) -> &[u8] {
    let i = s.iter().take_while(|&&b| crate::text::is_space(b)).count();
    &s[i..]
}

pub(crate) fn trim(s: &[u8]) -> &[u8] {
    let is_ws = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let a = s.iter().take_while(|&&b| is_ws(b)).count();
    let b = s.iter().rev().take_while(|&&b| is_ws(b)).count();
    &s[a..s.len().saturating_sub(b)]
}

pub(crate) fn find_subslice(s: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || s.len() < needle.len() {
        return None;
    }
    s.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn parent(s: &str) -> Option<&str> {
    s.rsplit_once('.').map(|(p, _)| p)
}

pub(crate) fn prefixes(opts: &Value, default: &str) -> (String, String) {
    let prefix = match get(opts, "prefix") {
        Some(Value::String(s)) => s.clone(),
        _ => default.to_owned(),
    };
    let ns_prefix = match get(opts, "ns-prefix") {
        Some(Value::String(s)) => s.clone(),
        _ => prefix.clone(),
    };
    (prefix, ns_prefix)
}

pub(crate) fn sorted_files<'a>(
    files: &'a [SourceFile],
    root: &str,
    accept: impl Fn(&str) -> bool,
) -> Vec<&'a SourceFile> {
    let mut sorted: Vec<&SourceFile> = files
        .iter()
        .filter(|f| accept(&relative_path(&f.path, root)))
        .collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    sorted
}

pub(crate) fn push_unique<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

pub(crate) fn push_edge(edges: &mut Vec<Value>, from: &Value, to: Value, kind: &str) {
    if *from != to {
        push_unique(
            edges,
            record(vec![
                ("from", from.clone()),
                ("to", to),
                ("kind", Value::keyword(kind)),
            ]),
        );
    }
}

pub(crate) fn class_record(id: &Value, ns: &str, name: String, lang: &str, file: String) -> Value {
    record(vec![
        ("id", id.clone()),
        ("ns", Value::String(ns.to_owned())),
        ("name", Value::String(name)),
        ("lang", Value::keyword(lang)),
        ("file", Value::String(file)),
    ])
}

fn blank(s: Option<&Value>) -> bool {
    match s {
        _ if !edn::record::truthy(s) => true,
        Some(Value::String(s)) => trim(s.as_bytes()).is_empty(),
        _ => false,
    }
}

fn as_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Keyword(n) | Value::Symbol(n) => n.clone(),
        _ => String::new(),
    }
}

pub fn id_of(ns: &str, prefix: Option<&Value>) -> Value {
    let mut ns = ns.to_owned();
    if let Some(prefix) = prefix.filter(|p| !blank(Some(p))) {
        let prefix = as_str(prefix);
        if ns.starts_with(&format!("{prefix}.")) {
            ns = ns[prefix.len() + 1..].to_owned();
        }
    }
    Value::keyword(&ns)
}

pub fn module_name(cid: &Value) -> String {
    let segment = {
        let name = id_name(cid);
        let stripped = name.strip_suffix('.').unwrap_or(&name);
        stripped.rsplit('.').next().unwrap_or(stripped).to_owned()
    };
    let mut words = Vec::new();
    for part in segment.split('-') {
        let mut chars = part.chars();
        let Some(first) = chars.next() else { continue };
        let rest: String = chars.collect();
        let rest = if part.chars().any(|c| c.is_ascii_uppercase()) {
            rest
        } else {
            rest.to_lowercase()
        };
        words.push(format!("{}{}", first.to_uppercase(), rest));
    }
    words.concat()
}

pub fn relative_path(path: &str, cwd: &str) -> String {
    let prefix = format!("{cwd}/");
    match path.strip_prefix(&prefix) {
        Some(rest) => rest.to_owned(),
        None => path.to_owned(),
    }
}

pub fn file_base(path: &str) -> Option<String> {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .map(str::to_owned)
}

pub fn ns_join(prefix: &str, relative: &str) -> String {
    if relative.is_empty() {
        prefix.to_owned()
    } else if prefix.is_empty() {
        relative.to_owned()
    } else {
        format!("{prefix}.{relative}")
    }
}

pub fn foreign_class(cid: &Value) -> Value {
    record(vec![
        ("id", cid.clone()),
        ("name", Value::String(id_name(cid))),
        ("ns", Value::String(id_name(cid))),
        ("foreign", Value::Bool(true)),
    ])
}
