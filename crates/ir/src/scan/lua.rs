use edn::Value;

use crate::scan::{self, Scanner, SourceFile, ident, in_hole};
use crate::text::{self, at, is_alpha_, is_space, is_word};
use crate::value::get_truthy as get;
use edn::record::{flag, record, seq};

const SKIP_DIRS: &[&str] = &[
    "lua_modules",
    "spec",
    "tests",
    "test",
    "dist",
    "build",
    "target",
    "out",
    "coverage",
];

fn keyword(s: &[u8], i: usize, w: &[u8]) -> bool {
    text::sub(s, i as i64, i as i64 + w.len() as i64 - 1) == w
        && !ident(at(s, i.wrapping_sub(1)))
        && !ident(at(s, i + w.len()))
}

fn long_end(s: &[u8], i: usize) -> Option<usize> {
    if at(s, i) != Some(b'[') {
        return None;
    }
    let mut j = i + 1;
    while at(s, j) == Some(b'=') {
        j += 1;
    }
    if at(s, j) != Some(b'[') {
        return None;
    }
    let eq_len = j - (i + 1);
    let mut close = vec![b']'];
    close.extend(std::iter::repeat_n(b'=', eq_len));
    close.push(b']');
    let start = i + eq_len + 2;
    match text::find_plain(s, &close, start) {
        Some(b) => Some(b + close.len()),
        None => Some(s.len() + 1),
    }
}

fn mask(source: &[u8]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut holes = Vec::new();
    let mut i = 1;
    while i <= source.len() {
        let c = at(source, i).unwrap();
        let mut finish = None;
        let mut quoted = false;
        if at(source, i) == Some(b'-') && at(source, i + 1) == Some(b'-') {
            finish = Some(
                long_end(source, i + 2)
                    .or_else(|| text::find_plain(source, b"\n", i))
                    .unwrap_or(source.len() + 1),
            );
        } else if c == b'"' || c == b'\'' {
            finish = Some(text::scan_quoted(source, i, c, None));
            quoted = true;
        } else if c == b'[' {
            finish = long_end(source, i);
        }
        if let Some(finish) = finish {
            let text = &source[i - 1..finish - 1];
            if quoted {
                out.extend_from_slice(text);
                holes.push((i + 1, (source.len() + 1).min(finish - 1)));
            } else {
                out.extend(text.iter().map(|&c| if c == b'\n' { c } else { b' ' }));
            }
            i = finish;
        } else {
            out.push(c);
            i += 1;
        }
    }
    (out, holes)
}

fn strip_spaces(s: &[u8]) -> usize {
    s.iter().take_while(|&&c| is_space(c)).count()
}

fn capture_dotted(s: &[u8]) -> Option<usize> {
    if !s.first().is_some_and(|&c| is_alpha_(c)) {
        return None;
    }
    let len = s
        .iter()
        .take_while(|&&c| is_word(c) || c == b'.' || c == b':')
        .count();
    Some(len)
}

fn match_local_function(rest: &[u8]) -> Option<Vec<u8>> {
    let s = rest.strip_prefix(b"local")?;
    let n = strip_spaces(s);
    if n == 0 {
        return None;
    }
    let s = s[n..].strip_prefix(b"function")?;
    let n = strip_spaces(s);
    if n == 0 {
        return None;
    }
    let len = capture_dotted(&s[n..])?;
    Some(s[n..n + len].to_vec())
}

fn match_local_assign_function(rest: &[u8]) -> Option<Vec<u8>> {
    let s = rest.strip_prefix(b"local")?;
    let n = strip_spaces(s);
    if n == 0 {
        return None;
    }
    let s = &s[n..];
    let len = capture_dotted(s)?;
    let captured = s[..len].to_vec();
    let s = &s[len..];
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"=")?;
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"function")?;
    if s.first().is_some_and(|&c| is_word(c)) {
        return None;
    }
    Some(captured)
}

fn match_function(rest: &[u8]) -> Option<Vec<u8>> {
    let s = rest.strip_prefix(b"function")?;
    let n = strip_spaces(s);
    if n == 0 {
        return None;
    }
    let len = capture_dotted(&s[n..])?;
    Some(s[n..n + len].to_vec())
}

fn match_assign_function(rest: &[u8]) -> Option<Vec<u8>> {
    let len = capture_dotted(rest)?;
    let s = &rest[len..];
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"=")?;
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"function")?;
    if s.first().is_some_and(|&c| is_word(c)) {
        return None;
    }
    Some(rest[..len].to_vec())
}

fn declaration(rest: &[u8], kw: Option<&str>) -> (Option<Vec<u8>>, bool) {
    match kw {
        Some("local") => (
            match_local_function(rest).or_else(|| match_local_assign_function(rest)),
            true,
        ),
        Some("function") => (match_function(rest), false),
        None => (match_assign_function(rest), false),
        _ => (None, false),
    }
}

fn statement_before(text: &[u8], i: usize) -> Vec<u8> {
    let before = &text[..i - 1];
    let start = before
        .iter()
        .rposition(|&c| c == b'\n' || c == b';')
        .map_or(0, |p| p + 1);
    before[start..].to_vec()
}

fn ends_with_local(s: &[u8]) -> bool {
    let end = s.iter().rposition(|&c| !is_space(c)).map_or(0, |p| p + 1);
    s[..end].ends_with(b"local")
}

fn find_binding(text: &[u8], pos: usize) -> Option<(usize, usize, Vec<u8>, Vec<u8>)> {
    for i in pos..=text.len() {
        if let Some((b, binding, module)) = match_binding_at(text, i) {
            return Some((i, b, binding, module));
        }
    }
    None
}

fn match_binding_at(t: &[u8], i: usize) -> Option<(usize, Vec<u8>, Vec<u8>)> {
    let mut p = i - 1;
    if !t.get(p..)?.starts_with(b"local") {
        return None;
    }
    p += 5;
    let spaces = t[p..].iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    p += spaces;
    if !t.get(p).is_some_and(|&c| is_alpha_(c)) {
        return None;
    }
    let binding_start = p;
    while t.get(p).is_some_and(|&c| is_word(c)) {
        p += 1;
    }
    let binding = t[binding_start..p].to_vec();
    p += t[p..].iter().take_while(|&&c| is_space(c)).count();
    if t.get(p) != Some(&b'=') {
        return None;
    }
    p += 1;
    p += t[p..].iter().take_while(|&&c| is_space(c)).count();
    match require_at(t, p + 1)? {
        Require::Module(module) => Some((p + 7, binding, module)),
        Require::Dynamic => None,
    }
}

enum Require {
    Module(Vec<u8>),
    Dynamic,
}

fn module_byte(c: u8) -> bool {
    is_word(c) || matches!(c, b'.' | b'-' | b'/')
}

fn required_name(s: &[u8]) -> Option<Vec<u8>> {
    if !s.first().is_some_and(|&c| is_alpha_(c)) {
        return None;
    }
    let len = s.iter().take_while(|&&c| module_byte(c)).count();
    Some(
        s[..len]
            .iter()
            .map(|&c| if c == b'/' { b'.' } else { c })
            .collect(),
    )
}

fn trim_end(s: &[u8]) -> &[u8] {
    &s[..s.iter().rposition(|&c| !is_space(c)).map_or(0, |p| p + 1)]
}

fn protected(text: &[u8], i: usize) -> bool {
    let Some(before) = trim_end(&text[..i - 1]).strip_suffix(b"(") else {
        return false;
    };
    let before = trim_end(before);
    before.len() >= 5 && keyword(text, before.len() - 4, b"pcall")
}

fn require_at(text: &[u8], i: usize) -> Option<Require> {
    if !keyword(text, i, b"require") {
        return None;
    }
    let after = text::sub(text, (i + 7) as i64, text.len() as i64);
    let after = &after[strip_spaces(after)..];
    let (call, tail) = match after.first() {
        Some(b'(') => (true, &after[1..]),
        Some(b',') if protected(text, i) => (true, &after[1..]),
        _ => (false, after),
    };
    let tail = &tail[strip_spaces(tail)..];
    match tail.first() {
        Some(&q @ (b'"' | b'\'')) => {
            let name = required_name(&tail[1..])?;
            let after = &tail[(text::scan_quoted(tail, 1, q, None) - 1).min(tail.len())..];
            if call && after[strip_spaces(after)..].starts_with(b"..") {
                Some(Require::Dynamic)
            } else {
                Some(Require::Module(name))
            }
        }
        Some(&c)
            if call
                && (is_alpha_(c) || c == b'(' || tail.starts_with(b"..."))
                && !matches!(at(text, i - 1), Some(b'.' | b':')) =>
        {
            Some(Require::Dynamic)
        }
        _ => None,
    }
}

fn skip_ws(t: &[u8], p: usize) -> usize {
    p + t[p.min(t.len())..]
        .iter()
        .take_while(|&&c| is_space(c))
        .count()
}

fn ident_end(t: &[u8], p: usize) -> Option<usize> {
    if !t.get(p).is_some_and(|&c| is_alpha_(c)) {
        return None;
    }
    Some(p + t[p..].iter().take_while(|&&c| is_word(c)).count())
}

fn literal_modules(t: &[u8], p: usize) -> Option<Vec<Vec<u8>>> {
    if t.get(p) != Some(&b'{') {
        return None;
    }
    let mut out = Vec::new();
    let mut p = skip_ws(t, p + 1);
    while t.get(p) != Some(&b'}') {
        let quote = *t.get(p).filter(|&&c| c == b'"' || c == b'\'')?;
        let start = p + 1;
        let len = t[start..]
            .iter()
            .take_while(|&&c| c != quote && c != b'\n')
            .count();
        let module = required_name(&t[start..start + len]).filter(|m| m.len() == len)?;
        if t.get(start + len) != Some(&quote) {
            return None;
        }
        out.push(module);
        p = skip_ws(t, start + len + 1);
        if matches!(t.get(p), Some(b',' | b';')) {
            p = skip_ws(t, p + 1);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn local_literal_modules(t: &[u8], name: &[u8], end: usize) -> Option<Vec<Vec<u8>>> {
    (0..end).rev().find_map(|j| {
        if !keyword(t, j + 1, b"local") {
            return None;
        }
        let p = skip_ws(t, j + 5);
        let e = ident_end(t, p)?;
        if &t[p..e] != name {
            return None;
        }
        let p = skip_ws(t, e);
        (t.get(p) == Some(&b'=')).then(|| literal_modules(t, skip_ws(t, p + 1)))?
    })
}

fn block_open(t: &[u8], holes: &[(usize, usize)], from: usize, to: usize) -> bool {
    let mut depth = 1usize;
    for j in from + 1..=to {
        if in_hole(holes, j) {
            continue;
        }
        if ["function", "if", "do", "repeat"]
            .iter()
            .any(|w| keyword(t, j, w.as_bytes()))
        {
            depth += 1;
        } else if keyword(t, j, b"end") || keyword(t, j, b"until") {
            depth -= 1;
            if depth == 0 {
                return false;
            }
        }
    }
    true
}

fn loop_literal_modules(t: &[u8], holes: &[(usize, usize)], i: usize) -> Option<Vec<Vec<u8>>> {
    let p = skip_ws(t, i - 1 + 7);
    let p = skip_ws(t, p + matches!(t.get(p), Some(b'(' | b',')) as usize);
    let name_end = ident_end(t, p)?;
    let name = &t[p..name_end];
    if t.get(skip_ws(t, name_end)) != Some(&b')') {
        return None;
    }
    let f = (0..i - 1)
        .rev()
        .find(|&j| !in_hole(holes, j + 1) && keyword(t, j + 1, b"for"))?;
    let q = skip_ws(t, f + 3);
    let q = skip_ws(t, ident_end(t, q)?);
    if t.get(q) != Some(&b',') {
        return None;
    }
    let q = skip_ws(t, q + 1);
    let e = ident_end(t, q)?;
    if &t[q..e] != name {
        return None;
    }
    let q = skip_ws(t, e);
    if !keyword(t, q + 1, b"in") {
        return None;
    }
    let q = skip_ws(t, q + 2);
    let e = ident_end(t, q)?;
    if !matches!(&t[q..e], b"ipairs" | b"pairs") {
        return None;
    }
    let q = skip_ws(t, e);
    if t.get(q) != Some(&b'(') {
        return None;
    }
    let q = skip_ws(t, q + 1);
    let (modules, q) = match ident_end(t, q) {
        Some(e) => (local_literal_modules(t, &t[q..e], f)?, e),
        None => {
            let close = q + t[q..].iter().position(|&c| c == b'}')?;
            (literal_modules(t, q)?, close + 1)
        }
    };
    let q = skip_ws(t, q);
    if t.get(q) != Some(&b')') {
        return None;
    }
    let q = skip_ws(t, q + 1);
    (keyword(t, q + 1, b"do") && block_open(t, holes, q + 2, i - 1)).then_some(modules)
}

fn line_of(text: &[u8], i: usize) -> i64 {
    text[..i - 1].iter().filter(|&&c| c == b'\n').count() as i64 + 1
}

fn track_brace(braces: usize, c: Option<u8>) -> usize {
    match c {
        Some(b'{') => braces + 1,
        Some(b'}') => braces.saturating_sub(1),
        _ => braces,
    }
}

fn track_block(blocks: &mut Vec<bool>, kw: Option<&str>) {
    match kw {
        Some("function") => blocks.push(true),
        Some("if" | "do" | "repeat") => blocks.push(false),
        Some("end" | "until") => {
            blocks.pop();
        }
        _ => {}
    }
}

fn dynamic_require_warning(file: &str, lines: &[Value]) -> Option<String> {
    let at: Vec<String> = lines
        .iter()
        .filter_map(|l| match l {
            Value::Integer(n) => Some(format!("{file}:{n}")),
            _ => None,
        })
        .collect();
    (!at.is_empty()).then(|| format!("Unresolved dynamic require: {}", at.join(", ")))
}

pub fn read_module(source: &[u8]) -> Value {
    let (text, holes) = mask(source);
    let mut requires = Vec::new();
    let mut defns = Vec::new();
    let mut bases: Vec<Value> = Vec::new();
    let mut bindings: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut base_names: Vec<Vec<u8>> = Vec::new();
    let mut dynamic_requires = Vec::new();
    let mut blocks: Vec<bool> = Vec::new();
    let mut braces: usize = 0;
    let mut pos = 1;
    while let Some((a, b, binding, module)) = find_binding(&text, pos) {
        if !in_hole(&holes, a) {
            bindings.push((binding, module));
        }
        pos = b + 1;
    }
    for i in 1..=text.len() {
        if in_hole(&holes, i) {
            continue;
        }
        match require_at(&text, i) {
            Some(Require::Module(m)) => requires.push(Value::String(text::text(&m))),
            Some(Require::Dynamic) => match loop_literal_modules(&text, &holes, i) {
                Some(modules) => {
                    requires.extend(modules.iter().map(|m| Value::String(text::text(m))))
                }
                None => dynamic_requires.push(Value::Integer(line_of(&text, i))),
            },
            None => {}
        }
        let c = at(&text, i);
        braces = track_brace(braces, c);
        let prev = at(&text, i.wrapping_sub(1));
        if ident(c) && !ident(prev) && prev != Some(b'.') && prev != Some(b':') {
            let mut kw_found = None;
            for word in ["function", "local", "if", "do", "repeat", "end", "until"] {
                if keyword(&text, i, word.as_bytes()) {
                    kw_found = Some(word);
                    break;
                }
            }
            let statement = statement_before(&text, i);
            if kw_found == Some("local") || !ends_with_local(&statement) {
                let (n, loc) = declaration(text::sub(&text, i as i64, text.len() as i64), kw_found);
                if let Some(n) = n {
                    defns.push(record(vec![
                        ("name", Value::String(text::text(&n))),
                        ("local", Value::Bool(loc)),
                        ("nested", Value::Bool(braces > 0 || blocks.contains(&true))),
                    ]));
                }
            }
            if blocks.is_empty() {
                let rest = text::sub(&text, i as i64, text.len() as i64);
                if keyword(&text, i, b"setmetatable") {
                    base_names.extend(match_setmetatable(rest).and_then(match_base));
                } else {
                    base_names
                        .extend(match_extend(rest).or_else(|| middleclass_base(rest, &bindings)));
                }
            }
            track_block(&mut blocks, kw_found);
        }
    }
    for b in &base_names {
        if let Some((_, module)) = bindings.iter().find(|(name, _)| name == b) {
            let v = Value::String(text::text(module));
            if !bases.contains(&v) {
                bases.push(v);
            }
        }
    }
    record(vec![
        ("requires", Value::Vector(requires)),
        ("defns", Value::Vector(defns)),
        ("bases", Value::Vector(bases)),
        ("dynamic-requires", Value::Vector(dynamic_requires)),
    ])
}

fn match_setmetatable(rest: &[u8]) -> Option<&[u8]> {
    let s = rest.strip_prefix(b"setmetatable")?;
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"(")?;
    Some(&s[strip_spaces(s)..])
}

fn match_extend(rest: &[u8]) -> Option<Vec<u8>> {
    let len = ident_end(rest, 0)?;
    let s = &rest[len..];
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b":")?;
    let s = &s[strip_spaces(s)..];
    let s = s
        .strip_prefix(b"extend")
        .or_else(|| s.strip_prefix(b"subclass"))?;
    let s = &s[strip_spaces(s)..];
    matches!(s.first(), Some(b'(' | b'"' | b'\'' | b'{')).then(|| rest[..len].to_vec())
}

fn middleclass_base(rest: &[u8], bindings: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    let len = ident_end(rest, 0)?;
    let (_, module) = bindings.iter().find(|(name, _)| *name == rest[..len])?;
    if module.rsplit(|&c| c == b'.').next() != Some(b"middleclass") {
        return None;
    }
    let s = &rest[len..];
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b"(")?;
    let s = &s[strip_spaces(s)..];
    let quote = *s.first().filter(|&&c| c == b'"' || c == b'\'')?;
    let close = text::scan_quoted(s, 1, quote, None) - 1;
    if close > s.len() || s[..close].contains(&b'\n') {
        return None;
    }
    let s = &s[close..];
    let s = &s[strip_spaces(s)..];
    let s = s.strip_prefix(b",")?;
    let s = &s[strip_spaces(s)..];
    let base = ident_end(s, 0)?;
    let after = &s[base..];
    (after[strip_spaces(after)..].first() == Some(&b')')).then(|| s[..base].to_vec())
}

fn constructor_end(s: &[u8]) -> Option<usize> {
    if s.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut k = 0;
    while k < s.len() {
        let c = s[k];
        match c {
            b'"' | b'\'' => {
                k = text::scan_quoted(s, k + 1, c, None) - 1;
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            _ => {}
        }
        k += 1;
    }
    None
}

fn index_field(s: &[u8]) -> Option<Vec<u8>> {
    let mut depth = 0usize;
    let mut k = 0;
    while k < s.len() {
        let c = s[k];
        match c {
            b'"' | b'\'' => {
                k = text::scan_quoted(s, k + 1, c, None) - 1;
                continue;
            }
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return None;
                }
            }
            _ => {}
        }
        if depth == 1 && matches!(c, b'{' | b',' | b';') {
            let f = &s[k + 1..];
            let f = &f[strip_spaces(f)..];
            if let Some(f) = f.strip_prefix(b"__index") {
                let f = &f[strip_spaces(f)..];
                if let Some(f) = f.strip_prefix(b"=") {
                    let f = &f[strip_spaces(f)..];
                    if let Some(len) = ident_end(f, 0) {
                        let after = &f[len..];
                        let after = &after[strip_spaces(after)..];
                        if matches!(after.first(), Some(b',' | b';' | b'}')) {
                            return Some(f[..len].to_vec());
                        }
                    }
                }
            }
        }
        k += 1;
    }
    None
}

fn match_base(tail: &[u8]) -> Option<Vec<u8>> {
    let rest: Option<&[u8]> = if tail.first() == Some(&b'{') {
        let s = &tail[constructor_end(tail)?..];
        let s = &s[strip_spaces(s)..];
        s.strip_prefix(b",").map(|s| &s[strip_spaces(s)..])
    } else if tail.first().is_some_and(|&c| is_alpha_(c)) {
        let len = tail
            .iter()
            .take_while(|&&c| is_word(c) || c == b'.')
            .count();
        let s = &tail[len..];
        let s = &s[strip_spaces(s)..];
        s.strip_prefix(b",").map(|s| &s[strip_spaces(s)..])
    } else {
        None
    };
    let rest = rest?;
    if rest.first() == Some(&b'{') {
        index_field(rest)
    } else if rest.first().is_some_and(|&c| is_alpha_(c)) {
        let len = rest.iter().take_while(|&&c| is_word(c)).count();
        let base = rest[..len].to_vec();
        let s = &rest[len..];
        let s = &s[strip_spaces(s)..];
        if s.first() == Some(&b')') {
            return Some(base);
        }
        None
    } else {
        None
    }
}

fn module_relative(path: &str, root: &str) -> String {
    let mut rel = scan::relative_path(path, root);
    for prefix in ["src/lua/", "src/", "lua/"] {
        if let Some(stripped) = rel.strip_prefix(prefix) {
            rel = stripped.to_owned();
        }
    }
    module_path(&rel)
}

fn module_path(rel: &str) -> String {
    let rel = rel.strip_suffix(".lua").unwrap_or(rel);
    let rel = if rel == "init" {
        ""
    } else {
        rel.strip_suffix("/init").unwrap_or(rel)
    };
    rel.replace('/', ".")
}

pub struct LuaScanner;

pub static SCANNER: LuaScanner = LuaScanner;

impl Scanner for LuaScanner {
    fn accepts(&self, relative: &str, opts: &Value) -> bool {
        if !relative.ends_with(".lua") || relative.ends_with("_spec.lua") {
            return false;
        }
        let excluded: Vec<&str> = seq(get(opts, "exclude"))
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        let mut rest = relative;
        while let Some((dir, tail)) = rest.split_once('/') {
            if dir.starts_with('.') || SKIP_DIRS.contains(&dir) || excluded.contains(&dir) {
                return false;
            }
            rest = tail;
        }
        true
    }

    fn accepts_directory(&self, relative: &str, opts: &Value) -> bool {
        self.accepts(&format!("{relative}/__module.lua"), opts)
    }

    fn scan(
        &self,
        root: &str,
        opts: &Value,
        files: &[SourceFile],
        cwd: &str,
    ) -> Result<Value, String> {
        let (prefix, ns_prefix) = scan::prefixes(opts, "app");
        let sorted = scan::sorted_files(files, root, |rel| self.accepts(rel, opts));
        let mut metas = Vec::new();
        let mut by_rel: Vec<(String, Value)> = Vec::new();
        let mut by_ns: Vec<(String, Value)> = Vec::new();
        let mut by_path: Vec<(String, Value)> = Vec::new();
        for f in &sorted {
            let rel = module_relative(&f.path, root);
            let ns = if rel == ns_prefix || rel.starts_with(&format!("{ns_prefix}.")) {
                rel.clone()
            } else {
                scan::ns_join(&ns_prefix, &rel)
            };
            let cid = scan::id_of(&ns, Some(&Value::String(prefix.clone())));
            metas.push((f, rel.clone(), ns.clone(), cid.clone()));
            for base in [root, cwd] {
                let path = module_path(&scan::relative_path(&f.path, base));
                if !path.is_empty() {
                    by_path.push((path, cid.clone()));
                }
            }
            if !rel.is_empty() {
                by_rel.push((rel, cid.clone()));
            }
            if !ns.is_empty() {
                by_ns.push((ns, cid));
            }
        }
        let resolve = |name: &str| {
            let package = name.strip_suffix(".init").unwrap_or(name);
            [name, package].into_iter().find_map(|n| {
                [&by_rel, &by_ns, &by_path]
                    .into_iter()
                    .find_map(|index| index.iter().find(|(r, _)| r == n))
                    .map(|(_, cid)| cid.clone())
            })
        };
        let mut classes = Vec::new();
        let mut edges: Vec<Value> = Vec::new();
        let mut foreigns: Vec<Value> = Vec::new();
        for (f, _, ns, cid) in &metas {
            let surface = read_module(&f.source);
            let file = scan::relative_path(&f.path, cwd);
            if let Some(warning) =
                dynamic_require_warning(&file, seq(get(&surface, "dynamic-requires")))
            {
                eprintln!("{warning}");
            }
            let mut ops = Vec::new();
            for d in seq(get(&surface, "defns")) {
                if !flag(d, "local") && !flag(d, "nested") {
                    ops.push(record(vec![
                        ("name", get(d, "name").cloned().unwrap_or(Value::Nil)),
                        ("text", get(d, "name").cloned().unwrap_or(Value::Nil)),
                    ]));
                }
            }
            let mut c = scan::class_record(
                cid,
                ns,
                scan::module_name(cid),
                "lua",
                scan::relative_path(&f.path, cwd),
            );
            edn::record::put(&mut c, "ops", Value::Vector(ops));
            classes.push(c);
            for n in seq(get(&surface, "bases")) {
                let Value::String(name) = n else { continue };
                if let Some(target) = resolve(name) {
                    scan::push_edge(&mut edges, cid, target, "inheritance");
                }
            }
            for n in seq(get(&surface, "requires")) {
                let Value::String(name) = n else { continue };
                let target = match resolve(name) {
                    Some(target) => target,
                    None => {
                        let foreign = Value::keyword(name);
                        scan::push_unique(&mut foreigns, foreign.clone());
                        foreign
                    }
                };
                scan::push_edge(&mut edges, cid, target, "dependency");
            }
        }
        for cid in foreigns {
            classes.push(scan::foreign_class(&cid));
        }
        Ok(record(vec![
            ("classes", Value::Vector(classes)),
            ("edges", Value::Vector(edges)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_scope_literal_require_loops_metatables_and_dynamic_warnings() {
        let src = "local Base = require('pkg.base')\n\
                   local M = setmetatable({ a = 1 }, { __index = Base })\n\
                   M.t = { f = function() end }\n\
                   function M.pub() end\n\
                   local mods = { 'x.y', 'z' }\n\
                   for _, m in ipairs(mods) do require(m) end\n\
                   require('dyn.' .. name)\n\
                   return M\n";
        let surface = read_module(src.as_bytes());
        let ops: Vec<&str> = seq(get(&surface, "defns"))
            .iter()
            .filter(|d| !flag(d, "local") && !flag(d, "nested"))
            .filter_map(|d| match get(d, "name") {
                Some(Value::String(s)) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(vec!["M.pub"], ops);
        let reqs: Vec<&str> = seq(get(&surface, "requires"))
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(vec!["pkg.base", "x.y", "z"], reqs);
        let bases: Vec<&str> = seq(get(&surface, "bases"))
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(vec!["pkg.base"], bases);
        assert!(dynamic_require_warning("a.lua", seq(get(&surface, "dynamic-requires"))).is_some());
    }
}
