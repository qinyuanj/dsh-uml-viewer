use std::collections::{HashMap, HashSet};

use edn::Value;

use crate::scan::{self, Scanner, SourceFile, find_subslice, in_hole};
use crate::text::{self, at, is_space};
use crate::value::get_truthy as get;
use edn::record::{record, seq};

fn is_rust_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn is_rust_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// `mask(source)`: comments blanked; strings and char literals kept as holes.
/// Block comments nest, and a raw string ends only at its closing quote and
/// `#`s, whatever quotes or backslashes it holds.
fn mask(source: &[u8]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut holes = Vec::new();
    let mut i = 1;
    while i <= source.len() {
        let c = at(source, i);
        let n = at(source, i + 1);
        if text::line_comment(c, n) {
            i = text::mask_line_comment(source, &mut out, i, None);
            continue;
        }
        if text::block_comment(c, n) {
            i = mask_nested_comment(source, &mut out, i);
            continue;
        }
        let mut finish = None;
        if let Some(raw) = raw_string(source, i) {
            finish = Some(raw);
        } else if c == Some(b'"') {
            finish = Some(text::scan_quoted(source, i, b'"', None));
        } else if c == Some(b'\'')
            && n.is_some()
            && n != Some(b'\\')
            && at(source, i + 2) == Some(b'\'')
        {
            finish = Some(i + 3);
        } else if c == Some(b'\'') && n == Some(b'\\') {
            finish = Some(text::find_plain(source, b"'", i + 3).unwrap_or(source.len()) + 1);
        }
        if let Some(finish) = finish {
            holes.push((i, finish));
            out.extend_from_slice(&source[i - 1..finish - 1]);
            i = finish;
        } else {
            out.push(c.unwrap());
            i += 1;
        }
    }
    (out, holes)
}

fn mask_nested_comment(source: &[u8], out: &mut Vec<u8>, i: usize) -> usize {
    let mut depth = 0usize;
    let mut j = i;
    while j <= source.len() {
        let rest = &source[j - 1..];
        if rest.starts_with(b"/*") {
            depth += 1;
            j += 2;
        } else if rest.starts_with(b"*/") {
            depth -= 1;
            j += 2;
            if depth == 0 {
                break;
            }
        } else {
            j += 1;
        }
    }
    let finish = j.min(source.len() + 1);
    out.extend(
        source[i - 1..finish - 1]
            .iter()
            .map(|&c| if c == b'\n' { c } else { b' ' }),
    );
    finish
}

/// The raw string at `i` (`r"…"`, `br#"…"#`, `cr##"…"##`): one past the
/// quote and `#`s that close it, or past the end when nothing does.
fn raw_string(source: &[u8], i: usize) -> Option<usize> {
    if at(source, i - 1).is_some_and(is_rust_ident) {
        return None;
    }
    let mut j = i;
    if matches!(at(source, j), Some(b'b' | b'c')) {
        j += 1;
    }
    if at(source, j) != Some(b'r') {
        return None;
    }
    let hashes = source[j..].iter().take_while(|&&c| c == b'#').count();
    j += 1 + hashes;
    if at(source, j) != Some(b'"') {
        return None;
    }
    let close = [&b"\""[..], &vec![b'#'; hashes]].concat();
    Some(text::find_plain(source, &close, j + 1).map_or(source.len() + 1, |p| p + close.len()))
}

fn paths(path: &[u8]) -> Vec<Vec<u8>> {
    let mut stripped = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        if path[i] == b'{' {
            while i < path.len() && path[i] != b'\n' {
                i += 1;
            }
        } else {
            stripped.push(path[i]);
            i += 1;
        }
    }
    let mut end = stripped.len();
    if let Some(pos) = find_last_as(&stripped) {
        end = pos;
    }
    let stripped = &stripped[..end];
    let mut xs = Vec::new();
    let mut rest = stripped;
    loop {
        match find_subslice(rest, b"::") {
            Some(p) => {
                let seg = text::trim(&rest[..p]);
                if !seg.is_empty() {
                    xs.push(seg.to_vec());
                }
                rest = &rest[p + 2..];
            }
            None => {
                let seg = text::trim(rest);
                if !seg.is_empty() {
                    xs.push(seg.to_vec());
                }
                break;
            }
        }
    }
    xs
}

type Import = (Vec<Vec<u8>>, Vec<u8>);

fn imports(tree: &[u8]) -> Vec<Import> {
    let mut out = Vec::new();
    expand_use(tree, &[], &mut out);
    out
}

fn expand_use(tree: &[u8], prefix: &[Vec<u8>], out: &mut Vec<Import>) {
    for item in split_top_level(tree) {
        let item = text::trim(item);
        if item.is_empty() {
            continue;
        }
        if let Some(open) = item.iter().position(|&c| c == b'{') {
            let close = closing_brace(item, open);
            let mut head = prefix.to_vec();
            head.extend(paths(&item[..open]));
            expand_use(&item[open + 1..close], &head, out);
            continue;
        }
        let (path, alias) = split_alias(item);
        let segs = if path == b"self" && !prefix.is_empty() {
            prefix.to_vec()
        } else {
            [prefix.to_vec(), paths(path)].concat()
        };
        if let Some(last) = segs.last() {
            let name = alias.unwrap_or(last).to_vec();
            out.push((segs, name));
        }
    }
}

fn split_top_level(s: &[u8]) -> Vec<&[u8]> {
    let mut items = Vec::new();
    let (mut depth, mut start) = (0usize, 0);
    for (i, &c) in s.iter().enumerate() {
        match c {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                items.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.push(&s[start..]);
    items
}

fn closing_brace(s: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &c) in s.iter().enumerate().skip(open) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    s.len()
}

fn split_alias(item: &[u8]) -> (&[u8], Option<&[u8]>) {
    let word_as = |p: usize| {
        item[p..].starts_with(b"as")
            && p > 0
            && is_space(item[p - 1])
            && item.get(p + 2).is_some_and(|&c| is_space(c))
    };
    match (0..item.len()).rev().find(|&p| word_as(p)) {
        Some(p) => (text::trim(&item[..p]), Some(text::trim(&item[p + 2..]))),
        None => (item, None),
    }
}

fn find_last_as(s: &[u8]) -> Option<usize> {
    let mut found = None;
    let mut start = 0;
    while let Some(off) = find_subslice(&s[start.min(s.len())..], b" as ") {
        let pos = start + off;
        if !s[pos..].contains(&b'\n') {
            found = Some(pos);
        }
        start = pos + 1;
    }
    found
}

fn balanced_parens(s: &[u8]) -> Option<usize> {
    if s.first() != Some(&b'(') {
        return None;
    }
    let mut depth = 0;
    for (i, &c) in s.iter().enumerate() {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_pub(s: &[u8], also_async: bool) -> &[u8] {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if let Some(rest) = s[spaces..].strip_prefix(b"pub")
        && let Some(len) = balanced_parens(rest)
    {
        let after = &rest[len..];
        let trailing = after.iter().take_while(|&&c| is_space(c)).count();
        if trailing > 0 {
            return strip_pub_simple(&after[trailing..], also_async);
        }
    }
    strip_pub_simple(s, also_async)
}

fn strip_pub_simple(s: &[u8], also_async: bool) -> &[u8] {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if let Some(rest) = s[spaces..].strip_prefix(b"pub") {
        let trailing = rest.iter().take_while(|&&c| is_space(c)).count();
        if trailing > 0 {
            let after = &rest[trailing..];
            if !also_async {
                return after;
            }
            return strip_async(after);
        }
    }
    if also_async {
        return strip_async(s);
    }
    s
}

fn strip_async(s: &[u8]) -> &[u8] {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if let Some(rest) = s[spaces..].strip_prefix(b"async") {
        let trailing = rest.iter().take_while(|&&c| is_space(c)).count();
        if trailing > 0 {
            return &rest[trailing..];
        }
    }
    s
}

fn match_command_attribute(s: &[u8]) -> Option<&[u8]> {
    let s = s.strip_prefix(b"#[")?;
    let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
    let s = s.strip_prefix(b"tauri")?;
    let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
    let s = s.strip_prefix(b"::")?;
    let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
    let s = s.strip_prefix(b"command")?;
    if s.first().is_some_and(|&c| crate::text::is_word(c)) {
        return None;
    }
    let close = s.iter().position(|&c| c == b']')?;
    Some(&s[close + 1..])
}

fn command(text: &[u8], at: usize) -> bool {
    let start = at.saturating_sub(240).max(1);
    let prefix = text::sub(text, start as i64, at as i64 - 1);
    let mut search = 0;
    while let Some(off) = find_subslice(&prefix[search..], b"#[") {
        let p = search + off;
        if let Some(rest) = match_command_attribute(&prefix[p..]) {
            let rest = strip_pub(rest, true);
            if rest.iter().all(|&c| is_space(c)) {
                return true;
            }
        }
        search = p + 2;
    }
    false
}

fn word_positions(text: &[u8], word: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut search = 0;
    while let Some(off) = find_subslice(&text[search.min(text.len())..], word) {
        let p = search + off;
        let before_ok = p == 0 || !crate::text::is_word(text[p - 1]);
        let after = p + word.len();
        let after_ok = after >= text.len() || !crate::text::is_word(text[after]);
        if before_ok && after_ok {
            out.push(p + 1);
        }
        search = after.max(p + 1);
    }
    out
}

pub fn read_module(source: &[u8]) -> Value {
    let (text, holes) = mask(source);
    let blocks = inline_mods(&text, &holes);
    let mut uses: Vec<(Vec<u8>, usize)> = Vec::new();
    let mut mods: Vec<Vec<u8>> = Vec::new();
    let mut impls: Vec<(Vec<u8>, usize)> = Vec::new();
    let mut commands: Vec<Vec<u8>> = Vec::new();
    let mut ops: Vec<Vec<u8>> = Vec::new();
    let mut publics: HashSet<Vec<u8>> = HashSet::new();
    let mut use_end = 0usize;
    let mut mod_end = 0usize;
    for i in 1..=text.len() {
        if i == 1 || at(&text, i - 1) == Some(b'\n') {
            let rest = &text[i - 1..];
            let body = strip_pub(rest, false);
            let u = match_use(body);
            let m = match_mod(body);
            if let Some(capture) = u
                && i > use_end
            {
                use_end = i + find_subslice(rest, b";").unwrap_or(rest.len() - 1);
                let depth = blocks.iter().filter(|b| b.holds(i)).count();
                if !in_hole(&holes, i)
                    && let Some(path) = out_of_inline_mods(text::trim(capture), depth)
                {
                    uses.push((path, i));
                }
            }
            if let Some(capture) = m
                && i > mod_end
            {
                mod_end = i + find_subslice(rest, b";").unwrap_or(rest.len() - 1);
                if !in_hole(&holes, i) && capture != b"tests" && !capture.ends_with(b"_tests") {
                    mods.push(capture.to_vec());
                }
            }
        }
    }
    for at_pos in word_positions(&text, b"pub") {
        if !in_hole(&holes, at_pos)
            && let Some(name) = match_pub_fn(&text[at_pos - 1 + 3..])
        {
            publics.insert(name);
        }
    }
    let mut functions: Vec<Vec<u8>> = Vec::new();
    for at_pos in word_positions(&text, b"fn") {
        if !in_hole(&holes, at_pos)
            && let Some(name) = match_fn_name(&text[at_pos - 1..])
        {
            functions.push(name.clone());
            if command(&text, at_pos) && !commands.contains(&name) {
                commands.push(name);
            }
        }
    }
    for n in &functions {
        if publics.contains(n) {
            if !ops.contains(n) {
                ops.push(n.clone());
            }
        } else {
            for cmd in &commands {
                if cmd == n && !ops.contains(n) {
                    ops.push(n.clone());
                }
            }
        }
    }
    for at_pos in word_positions(&text, b"impl") {
        if !in_hole(&holes, at_pos) {
            let rest = &text[at_pos - 1 + 4..];
            let mut tr = match_trait_for(rest);
            if starts_with_spaces_then(rest, b"<") {
                let generic: &[u8] = match_generic(rest).unwrap_or(&[]);
                let offset = find_subslice(rest, b"<").unwrap();
                let mut search = 0;
                while let Some(off) = find_subslice(&generic[search.min(generic.len())..], b">") {
                    let close = search + off;
                    if let Some(candidate) = match_trait_for(&rest[offset + close + 2..]) {
                        tr = Some(candidate);
                    }
                    search = close + 1;
                }
            }
            if let Some(tr) = tr
                && find_subslice(&tr, b":::").is_none()
                && tr.last() != Some(&b':')
            {
                impls.push((tr, at_pos));
            }
        }
    }
    let located = |xs: &[(Vec<u8>, usize)]| {
        let at = |at: &usize| Value::Integer(i64::try_from(*at).unwrap_or(i64::MAX));
        xs.iter()
            .map(|(x, i)| record(vec![("path", Value::String(text::text(x))), ("at", at(i))]))
            .collect()
    };
    record(vec![
        ("uses", Value::Vector(located(&uses))),
        (
            "mods",
            Value::Vector(mods.iter().map(|m| Value::String(text::text(m))).collect()),
        ),
        ("impls", Value::Vector(located(&impls))),
        (
            "commands",
            Value::Vector(
                commands
                    .iter()
                    .map(|c| Value::String(text::text(c)))
                    .collect(),
            ),
        ),
        (
            "ops",
            Value::Vector(ops.iter().map(|o| Value::String(text::text(o))).collect()),
        ),
    ])
}

fn match_use(body: &[u8]) -> Option<&[u8]> {
    let s = &body[body.iter().take_while(|&&c| is_space(c)).count()..];
    let s = s.strip_prefix(b"use")?;
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let s = &s[spaces..];
    let end = s.iter().position(|&c| c == b';')?;
    if end == 0 {
        return None;
    }
    Some(&s[..end])
}

fn match_mod(body: &[u8]) -> Option<&[u8]> {
    let s = &body[body.iter().take_while(|&&c| is_space(c)).count()..];
    let s = s.strip_prefix(b"mod")?;
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let s = &s[spaces..];
    if !s.first().is_some_and(|&c| is_rust_ident_start(c)) {
        return None;
    }
    let len = s.iter().take_while(|&&c| is_rust_ident(c)).count();
    let name = &s[..len];
    let s = &s[len..];
    let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
    s.strip_prefix(b";")?;
    Some(name)
}

fn match_inline_mod(s: &[u8]) -> Option<(Vec<u8>, usize)> {
    let rest = s.strip_prefix(b"mod")?;
    let spaces = rest.iter().take_while(|&&c| is_space(c)).count();
    let name = &rest[spaces..];
    if spaces == 0 || !name.first().is_some_and(|&c| is_rust_ident_start(c)) {
        return None;
    }
    let len = name.iter().take_while(|&&c| is_rust_ident(c)).count();
    let after = &name[len..];
    let gap = after.iter().take_while(|&&c| is_space(c)).count();
    (after.get(gap) == Some(&b'{')).then(|| (name[..len].to_vec(), s.len() - after.len() + gap))
}

struct Block {
    at: usize,
    name: Vec<u8>,
    open: usize,
    close: usize,
}

impl Block {
    fn holds(&self, i: usize) -> bool {
        i > self.open && i < self.close
    }
}

fn inline_mods(text: &[u8], holes: &[(usize, usize)]) -> Vec<Block> {
    let mut blocks = Vec::new();
    for at in word_positions(text, b"mod") {
        if !in_hole(holes, at)
            && let Some((name, off)) = match_inline_mod(&text[at - 1..])
        {
            let open = at + off;
            let close = closing(text, holes, open);
            blocks.push(Block {
                at,
                name,
                open,
                close,
            });
        }
    }
    blocks
}

fn closing(text: &[u8], holes: &[(usize, usize)], open: usize) -> usize {
    let mut hole = holes.partition_point(|&(_, b)| b <= open);
    let mut depth = 0usize;
    let mut j = open;
    while j <= text.len() {
        if let Some(&(a, b)) = holes.get(hole)
            && j >= a
        {
            j = b;
            hole += 1;
            continue;
        }
        match text[j - 1] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return j;
                }
            }
            _ => {}
        }
        j += 1;
    }
    text.len() + 1
}

fn scope(blocks: &[Block], i: usize) -> Option<&Block> {
    blocks.iter().filter(|b| b.holds(i)).max_by_key(|b| b.open)
}

fn reaches(blocks: &[Block], from: usize, at: usize) -> bool {
    scope(blocks, from).is_none_or(|b| b.holds(at))
}

fn out_of_inline_mods(path: &[u8], depth: usize) -> Option<Vec<u8>> {
    if depth == 0 {
        return Some(path.to_vec());
    }
    let mut rest = path;
    let mut climbed = 0;
    while climbed < depth
        && let Some(r) = rest.strip_prefix(b"super::")
    {
        rest = r;
        climbed += 1;
    }
    if climbed == depth && rest.starts_with(b"super::") {
        Some(rest.to_vec())
    } else if climbed == depth {
        Some([b"self::", rest].concat())
    } else if climbed == 0 && !rest.starts_with(b"self::") {
        Some(path.to_vec())
    } else {
        None
    }
}

fn match_pub_fn(s: &[u8]) -> Option<Vec<u8>> {
    let lead = s.iter().take_while(|&&c| is_space(c)).count();
    if lead == 0 {
        return None;
    }
    let mut rest = &s[lead..];
    if let Some(after) = rest.strip_prefix(b"async") {
        let trailing = after.iter().take_while(|&&c| is_space(c)).count();
        if trailing > 0 {
            rest = &after[trailing..];
        }
    }
    let rest = rest.strip_prefix(b"fn")?;
    let spaces = rest.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let rest = &rest[spaces..];
    if !rest.first().is_some_and(|&c| is_rust_ident_start(c)) {
        return None;
    }
    let len = rest.iter().take_while(|&&c| is_rust_ident(c)).count();
    Some(rest[..len].to_vec())
}

fn match_fn_name(s: &[u8]) -> Option<Vec<u8>> {
    let s = s.strip_prefix(b"fn")?;
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let s = &s[spaces..];
    if !s.first().is_some_and(|&c| is_rust_ident_start(c)) {
        return None;
    }
    let len = s.iter().take_while(|&&c| is_rust_ident(c)).count();
    Some(s[..len].to_vec())
}

fn match_trait_for(s: &[u8]) -> Option<Vec<u8>> {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let s = &s[spaces..];
    if !s.first().is_some_and(|&c| is_rust_ident_start(c)) {
        return None;
    }
    let len = s
        .iter()
        .take_while(|&&c| is_rust_ident(c) || c == b':')
        .count();
    let name = &s[..len];
    let s = &s[len..];
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    if spaces == 0 {
        return None;
    }
    let s = &s[spaces..];
    let s = s.strip_prefix(b"for")?;
    if s.first().is_some_and(|&c| is_space(c)) {
        Some(name.to_vec())
    } else {
        None
    }
}

fn starts_with_spaces_then(s: &[u8], lit: &[u8]) -> bool {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    s[spaces..].starts_with(lit)
}

fn match_generic(s: &[u8]) -> Option<&[u8]> {
    let spaces = s.iter().take_while(|&&c| is_space(c)).count();
    let s = &s[spaces..];
    let s = s.strip_prefix(b"<")?;
    let end = s
        .iter()
        .position(|&c| c == b';' || c == b'{')
        .unwrap_or(s.len());
    Some(&s[..end])
}

fn parent(path: &str) -> Option<String> {
    match path.rsplit_once('/') {
        Some((p, last)) if !last.is_empty() => Some(p.to_owned()),
        _ => None,
    }
}

pub struct RustScanner;

pub static SCANNER: RustScanner = RustScanner;

fn metadata_paths(root: &str) -> Vec<String> {
    let mut out = vec![format!("{root}/Cargo.toml")];
    if let Some(p) = parent(root) {
        out.push(format!("{p}/Cargo.toml"));
    }
    out
}

fn manifest<'a>(root: &str, by_path: &HashMap<String, &'a SourceFile>) -> Option<&'a [u8]> {
    metadata_paths(root)
        .iter()
        .find_map(|path| by_path.get(path).map(|f| f.source.as_slice()))
}

fn crate_ident(name: &[u8]) -> Vec<u8> {
    name.iter()
        .map(|&c| if c == b'-' { b'_' } else { c })
        .collect()
}

fn lib_name(root: &str, by_path: &HashMap<String, &SourceFile>) -> Option<Vec<u8>> {
    let cargo = manifest(root, by_path)?;
    table_name(cargo, b"[lib]")
        .or_else(|| {
            by_path
                .contains_key(&format!("{root}/lib.rs"))
                .then(|| table_name(cargo, b"[package]"))
                .flatten()
        })
        .map(|n| crate_ident(&n))
}

fn table_name(cargo: &[u8], header: &[u8]) -> Option<Vec<u8>> {
    let b = find_subslice(cargo, header).map(|a| a + header.len())?;
    let finish = find_subslice(&cargo[b..], b"\n[")
        .map(|p| b + p)
        .unwrap_or(cargo.len());
    let body = &cargo[b..finish];
    let mut search = 0;
    while search <= body.len() {
        let at_line_start = search == 0 || body[search - 1] == b'\n';
        if at_line_start && body[search..].starts_with(b"name") {
            let s = &body[search + 4..];
            let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
            if let Some(s) = s.strip_prefix(b"=") {
                let s = &s[s.iter().take_while(|&&c| is_space(c)).count()..];
                if let Some(s) = s.strip_prefix(b"\"")
                    && let Some(end) = s.iter().position(|&c| c == b'"')
                {
                    return Some(s[..end].to_vec());
                }
            }
        }
        match body[search..].iter().position(|&c| c == b'\n') {
            Some(off) => search += off + 1,
            None => break,
        }
    }
    None
}

fn dependencies(root: &str, by_path: &HashMap<String, &SourceFile>) -> Vec<Vec<u8>> {
    let Some(cargo) = manifest(root, by_path) else {
        return Vec::new();
    };
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut listing = false;
    let mut value = ManifestValue::default();
    for line in cargo.split(|&c| c == b'\n') {
        let line = text::trim(line);
        let header = !value.continuing() && line.starts_with(b"[");
        let name = if header {
            value = ManifestValue::default();
            let header = line.split(|&c| c == b'#').next().unwrap_or_default();
            let table = dependency_table(text::trim(header));
            listing = table.is_some_and(|t| t.is_empty());
            table.filter(|t| !t.is_empty())
        } else if listing && !value.continuing() {
            let key = line
                .iter()
                .take_while(|&&c| is_rust_ident(c) || c == b'-')
                .count();
            let after = text::trim(&line[key..]);
            (key > 0 && (after.starts_with(b"=") || after.starts_with(b"."))).then(|| &line[..key])
        } else {
            None
        };
        if let Some(name) = name.map(crate_ident)
            && !out.contains(&name)
        {
            out.push(name);
        }
        if listing && !header {
            scan_manifest_value(line, &mut value);
        }
    }
    out
}

fn dependency_table(header: &[u8]) -> Option<&[u8]> {
    let h = header.strip_prefix(b"[")?.strip_suffix(b"]")?;
    let rest = match h.strip_prefix(b"dependencies") {
        Some(rest) => rest,
        None => {
            let t = h.strip_prefix(b"target.")?;
            let p = find_subslice(t, b".dependencies")?;
            &t[p + b".dependencies".len()..]
        }
    };
    if rest.is_empty() {
        Some(rest)
    } else {
        rest.strip_prefix(b".")
    }
}

#[derive(Clone, Copy)]
enum ManifestString {
    Basic,
    Literal,
    MultilineBasic,
    MultilineLiteral,
}

#[derive(Default)]
struct ManifestValue {
    depth: usize,
    string: Option<ManifestString>,
}

impl ManifestValue {
    fn continuing(&self) -> bool {
        self.depth > 0 || self.string.is_some()
    }
}

fn scan_manifest_value(line: &[u8], value: &mut ManifestValue) {
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(string) = value.string {
            match string {
                ManifestString::Basic => match rest[0] {
                    b'\\' => i = (i + 2).min(line.len()),
                    b'"' => {
                        value.string = None;
                        i += 1;
                    }
                    _ => i += 1,
                },
                ManifestString::Literal => {
                    if rest[0] == b'\'' {
                        value.string = None;
                    }
                    i += 1;
                }
                ManifestString::MultilineBasic => {
                    if rest.starts_with(b"\"\"\"") {
                        value.string = None;
                        i += 3;
                    } else if rest[0] == b'\\' {
                        i = (i + 2).min(line.len());
                    } else {
                        i += 1;
                    }
                }
                ManifestString::MultilineLiteral => {
                    if rest.starts_with(b"'''") {
                        value.string = None;
                        i += 3;
                    } else {
                        i += 1;
                    }
                }
            }
            continue;
        }
        if rest.starts_with(b"\"\"\"") {
            value.string = Some(ManifestString::MultilineBasic);
            i += 3;
            continue;
        }
        if rest.starts_with(b"'''") {
            value.string = Some(ManifestString::MultilineLiteral);
            i += 3;
            continue;
        }
        match rest[0] {
            b'#' => break,
            b'"' => {
                value.string = Some(ManifestString::Basic);
                i += 1;
            }
            b'\'' => {
                value.string = Some(ManifestString::Literal);
                i += 1;
            }
            b'{' | b'[' | b'(' => {
                value.depth += 1;
                i += 1;
            }
            b'}' | b']' | b')' => {
                value.depth = value.depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    if matches!(
        value.string,
        Some(ManifestString::Basic | ManifestString::Literal)
    ) {
        // Ordinary TOML strings cannot continue on the next line. Recover at
        // the physical line boundary rather than hiding later dependencies.
        value.string = None;
    }
}

fn inline_paths(text: &[u8], holes: &[(usize, usize)], word: &[u8]) -> Vec<(usize, Vec<Vec<u8>>)> {
    let mut needle = word.to_vec();
    needle.extend_from_slice(b"::");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(off) = find_subslice(&text[pos..], &needle) {
        let a = pos + off;
        pos = a + needle.len();
        let lead = if text[..a].ends_with(b"::") { a - 2 } else { a };
        let before = lead.checked_sub(1).map(|b| text[b]);
        let method = text[..lead]
            .iter()
            .rposition(|&c| !is_space(c))
            .is_some_and(|b| text[b] == b'.' && (b == 0 || text[b - 1] != b'.'));
        if before.is_some_and(|c| is_rust_ident(c) || c == b':') || method || in_hole(holes, a + 1)
        {
            continue;
        }
        let mut segs = vec![word.to_vec()];
        let mut rest = &text[pos..];
        loop {
            let n = rest.iter().take_while(|&&c| is_rust_ident(c)).count();
            if n == 0 {
                break;
            }
            segs.push(rest[..n].to_vec());
            match rest[n..].strip_prefix(b"::") {
                Some(r) => rest = r,
                None => break,
            }
        }
        out.push((a + 1, segs));
    }
    out
}

enum Target {
    Module(Value),
    Foreign(Value),
}

fn qualified(segs: &[Vec<u8>]) -> Option<Value> {
    let idents: Vec<String> = segs
        .iter()
        .take_while(|s| {
            s.first().is_some_and(|&c| is_rust_ident_start(c))
                && s.iter().all(|&c| is_rust_ident(c))
        })
        .map(|s| text::text(s))
        .collect();
    (!idents.is_empty()).then(|| Value::keyword(&idents.join(".")))
}

fn position(site: &Value) -> usize {
    match get(site, "at") {
        Some(Value::Integer(i)) => usize::try_from(*i).unwrap_or(usize::MAX),
        _ => 0,
    }
}

fn site_path(site: &Value) -> Option<&str> {
    match get(site, "path") {
        Some(Value::String(path)) => Some(path),
        _ => None,
    }
}

fn binding(surface: &Value, blocks: &[Block], name: &[u8], at: usize) -> Option<Vec<Vec<u8>>> {
    seq(get(surface, "uses"))
        .iter()
        .rev()
        .filter(|site| reaches(blocks, position(site), at))
        .flat_map(|site| {
            site_path(site)
                .map(|path| imports(path.as_bytes()))
                .unwrap_or_default()
        })
        .find_map(|(segs, bound)| (bound == name).then_some(segs))
}

fn push_new(xs: &mut Vec<Value>, x: Value) {
    if !xs.contains(&x) {
        xs.push(x);
    }
}

fn module_relative(path: &str, root: &str) -> String {
    let rel = scan::relative_path(path, root);
    if rel == "lib.rs" || rel == "mod.rs" {
        return String::new();
    }
    let rel = rel.strip_suffix("/mod.rs").unwrap_or(&rel);
    let rel = rel.strip_suffix(".rs").unwrap_or(rel);
    rel.replace('/', ".")
}

fn resolve_mod(path: &str, name: &[u8], by_path: &HashMap<String, &SourceFile>) -> Option<String> {
    let base = scan::file_base(path)?;
    let mut dir = parent(path)?;
    if base != "lib.rs" && base != "main.rs" && base != "mod.rs" {
        let stem = base.strip_suffix(".rs").unwrap_or(&base);
        dir = format!("{dir}/{stem}");
    }
    let name = text::text(name);
    [format!("{dir}/{name}.rs"), format!("{dir}/{name}/mod.rs")]
        .into_iter()
        .find(|p| by_path.contains_key(p))
}

impl Scanner for RustScanner {
    fn accepts(&self, relative: &str, _opts: &Value) -> bool {
        relative.ends_with(".rs") || relative.ends_with("/Cargo.toml") || relative == "Cargo.toml"
    }

    fn metadata_paths(&self, root: &str) -> Vec<String> {
        metadata_paths(root)
    }

    fn scan(
        &self,
        root: &str,
        opts: &Value,
        files: &[SourceFile],
        cwd: &str,
    ) -> Result<Value, String> {
        let (prefix, ns_prefix) = scan::prefixes(opts, "rust");
        let by_path: HashMap<String, &SourceFile> =
            files.iter().map(|f| (f.path.clone(), f)).collect();
        let mut surfaces: HashMap<String, Value> = HashMap::new();
        let surface = |path: &str,
                       surfaces: &mut HashMap<String, Value>,
                       by_path: &HashMap<String, &SourceFile>| {
            surfaces
                .entry(path.to_owned())
                .or_insert_with(|| read_module(&by_path[path].source))
                .clone()
        };
        let mut queue: Vec<(String, String)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut reachable: Vec<String> = Vec::new();
        let mut module_roots: HashMap<String, String> = HashMap::new();
        for n in ["lib.rs", "main.rs"] {
            let p = format!("{root}/{n}");
            if by_path.contains_key(&p) {
                queue.push((p.clone(), p));
            }
        }
        let mut at = 0;
        while at < queue.len() {
            let (path, crate_root) = queue[at].clone();
            at += 1;
            if seen.insert(path.clone()) {
                module_roots.insert(path.clone(), crate_root.clone());
                reachable.push(path.clone());
                for n in seq(get(&surface(&path, &mut surfaces, &by_path), "mods")) {
                    if let Value::String(n) = n
                        && let Some(child) = resolve_mod(&path, n.as_bytes(), &by_path)
                        && !seen.contains(&child)
                    {
                        queue.push((child, crate_root.clone()));
                    }
                }
            }
        }
        reachable.sort();
        let mut metas = Vec::new();
        let mut by_rel: Vec<(String, Value)> = Vec::new();
        let mut by_file: HashMap<&str, usize> = HashMap::new();
        let mut lib_id: Option<Value> = None;
        let name = lib_name(root, &by_path);
        let deps = dependencies(root, &by_path);
        for path in &reachable {
            let rel = module_relative(path, root);
            let ns = scan::ns_join(&ns_prefix, &rel);
            let id = scan::id_of(&ns, Some(&Value::String(prefix.clone())));
            by_file.insert(path.as_str(), metas.len());
            if !by_rel.iter().any(|(r, _)| *r == rel) {
                by_rel.push((rel.clone(), id.clone()));
            }
            if rel.is_empty() && lib_id.is_none() {
                lib_id = Some(id.clone());
            }
            metas.push((path.clone(), rel, ns, id));
        }
        let suffix = |s: &str| -> Option<Value> {
            let mut s = s.trim_start_matches('.').trim_end_matches('.');
            while !s.is_empty() {
                if let Some((_, id)) = by_rel.iter().find(|(r, _)| r == s) {
                    return Some(id.clone());
                }
                s = s.rsplit_once('.').map_or("", |(parent, _)| parent);
            }
            None
        };
        let root_ids: HashMap<String, Value> = metas
            .iter()
            .filter(|m| module_roots.get(&m.0) == Some(&m.0))
            .map(|m| (m.0.clone(), m.3.clone()))
            .collect();
        let main_rs = format!("{root}/main.rs");
        let resolve = |segs: &[Vec<u8>], m: &(String, String, String, Value)| -> Option<Value> {
            let head = segs.first()?.clone();
            let tail: Vec<String> = segs[1..].iter().map(|s| text::text(s)).collect();
            let tail = tail.join(".");
            let crate_root = module_roots
                .get(&m.0)
                .and_then(|path| root_ids.get(path))
                .cloned();
            let relative = if m.0 == main_rs { "" } else { m.1.as_str() };
            match head.as_slice() {
                b"crate" => suffix(&tail).or(crate_root),
                b"self" => {
                    let found = suffix(&scan::ns_join(relative, &tail));
                    if relative.is_empty() {
                        found.or(crate_root)
                    } else {
                        found
                    }
                }
                b"super" => {
                    let mut base = relative.to_owned();
                    let mut next = 1;
                    loop {
                        if base.is_empty() {
                            return None;
                        }
                        base = base
                            .rsplit_once('.')
                            .map(|(p, _)| p)
                            .unwrap_or("")
                            .to_owned();
                        if segs.get(next).is_some_and(|s| s == b"super") {
                            next += 1;
                        } else {
                            break;
                        }
                    }
                    let tail: Vec<String> = segs[next..].iter().map(|s| text::text(s)).collect();
                    let found = suffix(&scan::ns_join(&base, &tail.join(".")));
                    if base.is_empty() {
                        found.or(crate_root)
                    } else {
                        found
                    }
                }
                _ => {
                    if Some(&head) == name.as_ref() {
                        suffix(&tail).or_else(|| lib_id.clone())
                    } else {
                        None
                    }
                }
            }
        };
        let target = |segs: &[Vec<u8>],
                      m: &(String, String, String, Value),
                      local: &[Value],
                      external: bool|
         -> Option<Target> {
            let head = segs.first()?;
            if matches!(head.as_slice(), b"crate" | b"self" | b"super")
                || Some(head) == name.as_ref()
            {
                resolve(segs, m).map(Target::Module)
            } else if local.contains(&Value::String(text::text(head))) {
                resolve(&[&[b"self".to_vec()], segs].concat(), m).map(Target::Module)
            } else if external {
                qualified(segs).map(Target::Foreign)
            } else {
                None
            }
        };
        let mut classes = Vec::new();
        let mut edges: Vec<Value> = Vec::new();
        let mut foreigns: Vec<Value> = Vec::new();
        let mut commands_map: Vec<(Value, Value)> = Vec::new();
        let project_ids: HashSet<String> = metas
            .iter()
            .map(|m| crate::value::encode_key(&m.3))
            .collect();
        let collides = |id: &Value| {
            project_ids.contains(&crate::value::encode_key(id))
                && edn::record::local_name(id)
                    .and_then(|path| path.split('.').next())
                    .is_some_and(|head| deps.iter().any(|d| d.as_slice() == head.as_bytes()))
        };
        for m in &metas {
            let s = surface(&m.0, &mut surfaces, &by_path);
            let ops: Vec<Value> = seq(get(&s, "ops"))
                .iter()
                .map(|n| record(vec![("name", n.clone()), ("text", n.clone())]))
                .collect();
            let mut c = record(vec![
                ("id", m.3.clone()),
                ("ns", Value::String(m.2.clone())),
                (
                    "name",
                    Value::String(scan::file_base(&m.0).unwrap_or_default()),
                ),
                ("lang", Value::keyword("rust")),
                ("file", Value::String(scan::relative_path(&m.0, cwd))),
            ]);
            if let Some(name) = &name {
                edn::record::put(&mut c, "scan-crate", Value::String(text::text(name)));
            }
            if !ops.is_empty() {
                edn::record::put(&mut c, "ops", Value::Vector(ops));
            }
            classes.push(c);
            let mut requires: Vec<Value> = Vec::new();
            let mut externs: Vec<Value> = Vec::new();
            let mut impls: Vec<Value> = Vec::new();
            for n in seq(get(&s, "mods")) {
                if let Value::String(n) = n
                    && let Some(path) = resolve_mod(&m.0, n.as_bytes(), &by_path)
                {
                    let id = metas[by_file[path.as_str()]].3.clone();
                    if !requires.contains(&id) {
                        requires.push(id);
                    }
                }
            }
            let local = seq(get(&s, "mods")).to_vec();
            for u in seq(get(&s, "uses")) {
                let Some(path) = site_path(u) else {
                    continue;
                };
                for (segs, _) in imports(path.as_bytes()) {
                    match target(&segs, m, &local, true) {
                        Some(Target::Module(id)) => push_new(&mut requires, id),
                        Some(Target::Foreign(id)) if !collides(&id) => {
                            push_new(&mut foreigns, id.clone());
                            push_new(&mut externs, id);
                        }
                        _ => {}
                    }
                }
            }
            let (text_masked, holes) = mask(&by_path[&m.0].source);
            let blocks = inline_mods(&text_masked, &holes);
            let heads = [b"crate".to_vec(), b"self".to_vec(), b"super".to_vec()];
            for head in heads.iter().chain(&name) {
                for (at, segs) in inline_paths(&text_masked, &holes, head) {
                    let depth = blocks.iter().filter(|b| b.holds(at)).count();
                    let path = [segs.join(&b"::"[..]), b"::".to_vec()].concat();
                    if let Some(path) = out_of_inline_mods(&path, depth)
                        && let Some(id) = resolve(&paths(&path), m)
                    {
                        push_new(&mut requires, id);
                    }
                }
            }
            for dep in &deps {
                if Some(dep) == name.as_ref() {
                    continue;
                }
                for (at, segs) in inline_paths(&text_masked, &holes, dep) {
                    let module = local.contains(&Value::String(text::text(dep)))
                        || blocks
                            .iter()
                            .any(|b| b.name == *dep && reaches(&blocks, b.at, at));
                    let imported =
                        binding(&s, &blocks, dep, at).is_some_and(|b| b.first() != Some(dep));
                    if module || imported {
                        continue;
                    }
                    if let Some(id) = qualified(&segs)
                        && !collides(&id)
                    {
                        push_new(&mut foreigns, id.clone());
                        push_new(&mut externs, id);
                    }
                }
            }
            for site in seq(get(&s, "impls")) {
                let Some(tr) = site_path(site) else {
                    continue;
                };
                let at = position(site);
                let segs = paths(tr.as_bytes());
                let bound = segs
                    .first()
                    .and_then(|head| binding(&s, &blocks, head, at))
                    .map(|b| [b, segs[1..].to_vec()].concat());
                let listed = segs.first().is_some_and(|head| deps.contains(head));
                let found = bound
                    .and_then(|b| target(&b, m, &local, true))
                    .or_else(|| target(&segs, m, &local, listed))
                    .or_else(|| {
                        let first = text::text(segs.first()?);
                        by_rel
                            .iter()
                            .find(|(r, _)| *r == first)
                            .map(|(_, id)| Target::Module(id.clone()))
                    });
                match found {
                    Some(Target::Module(id)) => push_new(&mut impls, id),
                    Some(Target::Foreign(id)) if !collides(&id) => {
                        push_new(&mut foreigns, id.clone());
                        push_new(&mut impls, id);
                    }
                    _ => {}
                }
            }
            for (group, kind) in [
                (&requires, "dependency"),
                (&externs, "dependency"),
                (&impls, "implements"),
            ] {
                for to in group {
                    if m.3 != *to {
                        let e = record(vec![
                            ("from", m.3.clone()),
                            ("to", to.clone()),
                            ("kind", Value::keyword(kind)),
                        ]);
                        if !edges.contains(&e) {
                            edges.push(e);
                        }
                    }
                }
            }
            let cmds = seq(get(&s, "commands"));
            if !cmds.is_empty() {
                commands_map.push((m.3.clone(), Value::Vector(cmds.to_vec())));
            }
        }
        for id in foreigns {
            if !project_ids.contains(&crate::value::encode_key(&id)) {
                let mut c = scan::foreign_class(&id);
                edn::record::put(&mut c, "qualified", Value::Bool(true));
                if let Some(krate) =
                    edn::record::local_name(&id).and_then(|path| path.split('.').next())
                {
                    edn::record::put(&mut c, "scan-crate", Value::String(krate.to_owned()));
                }
                classes.push(c);
            }
        }
        Ok(record(vec![
            ("classes", Value::Vector(classes)),
            ("edges", Value::Vector(edges)),
            ("commands", Value::Map(commands_map)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uses(source: &str) -> Vec<String> {
        seq(get(&read_module(source.as_bytes()), "uses"))
            .iter()
            .filter_map(|u| site_path(u).map(str::to_owned))
            .collect()
    }

    fn file(path: &str, source: &str) -> SourceFile {
        SourceFile {
            path: path.to_owned(),
            source: source.as_bytes().to_vec(),
        }
    }

    #[test]
    fn inline_mod_super_grouped_use_and_raw_string_masking() {
        let source = "use super::sibling;\nuse crate::a::{b, c::D};\n\
                      #[cfg(test)]\nmod tests {\n    use super::*;\n    mod deeper {\n        use super::super::x::Y;\n    }\n}\n\
                      /* nested /* use fake::a; */ */ const S: &str = r#\"use fake::b;\"#;\n\
                      use crate::after;\n";
        assert_eq!(
            vec![
                "super::sibling",
                "crate::a::{b, c::D}",
                "self::*",
                "self::x::Y",
                "crate::after"
            ],
            uses(source)
        );
    }

    #[test]
    fn manifest_deps_inline_paths_and_split_unit_test_skip() {
        let manifest = "[package]\nname = \"app\"\n[dependencies]\nserde = \"1\"\n\
                        [target.'cfg(windows)'.dependencies]\nwinapi = \"0.3\"\n";
        let files = vec![
            file("/p/Cargo.toml", manifest),
            file(
                "/p/src/lib.rs",
                "mod a;\npub fn f() { serde::de::value(); }\n",
            ),
            file("/p/src/a.rs", "pub fn g() {}\n#[cfg(test)]\nmod tests;\n"),
            file("/p/src/a/tests.rs", "use winapi::foo;\n"),
        ];
        let opts = record(vec![("prefix", Value::String("app".to_owned()))]);
        let g = SCANNER.scan("/p/src", &opts, &files, "/p").unwrap();
        let ids: Vec<String> = seq(get(&g, "classes"))
            .iter()
            .map(|c| crate::value::id_name(get(c, "id").unwrap()))
            .collect();
        assert!(
            ids.iter()
                .any(|id| id == "serde" || id.starts_with("serde.")),
            "{ids:?}"
        );
        assert!(
            !ids.contains(&"a.tests".to_owned()) && !ids.contains(&"winapi".to_owned()),
            "{ids:?}"
        );
    }
}
