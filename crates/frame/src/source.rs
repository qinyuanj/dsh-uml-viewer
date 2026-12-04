use crate::theme::{self, RowMarker};

/// What a class card asks to open: a module (no name) or one member.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ident {
    pub lang: Option<String>,
    pub file: Option<String>,
    pub ns: Option<String>,
    pub name: Option<String>,
}

/// Filesystem boundary: an optional project root for relative files.
pub struct Files<'a> {
    pub root: Option<String>,
    pub read: &'a dyn Fn(&str) -> Option<String>,
    pub is_file: &'a dyn Fn(&str) -> bool,
}

/// An opened source: the whole file and, for a member, its 1-based line.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub file: String,
    pub body: String,
    pub line: Option<usize>,
    pub lang: Option<String>,
    pub title: String,
}

#[derive(Debug, Clone)]
enum Class {
    Lit(u8),
    Space,
    Alnum,
    Alpha,
    Set { negate: bool, items: Vec<SetItem> },
}

#[derive(Debug, Clone)]
enum SetItem {
    Range(u8, u8),
    Class(Class),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Quant {
    One,
    Plus,
    Star,
    Optional,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

impl Class {
    fn matches(&self, b: u8) -> bool {
        match self {
            Class::Lit(c) => *c == b,
            Class::Space => is_space(b),
            Class::Alnum => b.is_ascii_alphanumeric(),
            Class::Alpha => b.is_ascii_alphabetic(),
            Class::Set { negate, items } => {
                let hit = items.iter().any(|item| match item {
                    SetItem::Range(lo, hi) => (*lo..=*hi).contains(&b),
                    SetItem::Class(c) => c.matches(b),
                });
                hit != *negate
            }
        }
    }
}

fn escape_class(c: u8) -> Class {
    match c {
        b's' => Class::Space,
        b'w' => Class::Alnum,
        b'a' => Class::Alpha,
        other => Class::Lit(other),
    }
}

fn compile(pattern: &[u8]) -> Vec<(Class, Quant)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < pattern.len() {
        let class = match pattern[i] {
            b'%' if i + 1 < pattern.len() => {
                i += 2;
                escape_class(pattern[i - 1])
            }
            b'[' => {
                i += 1;
                let negate = pattern.get(i) == Some(&b'^');
                if negate {
                    i += 1;
                }
                let mut items = Vec::new();
                let mut first = true;
                while i < pattern.len() && (first || pattern[i] != b']') {
                    first = false;
                    if pattern[i] == b'%' && i + 1 < pattern.len() {
                        items.push(SetItem::Class(escape_class(pattern[i + 1])));
                        i += 2;
                    } else if i + 2 < pattern.len()
                        && pattern[i + 1] == b'-'
                        && pattern[i + 2] != b']'
                    {
                        items.push(SetItem::Range(pattern[i], pattern[i + 2]));
                        i += 3;
                    } else {
                        items.push(SetItem::Class(Class::Lit(pattern[i])));
                        i += 1;
                    }
                }
                i += 1;
                Class::Set { negate, items }
            }
            c => {
                i += 1;
                Class::Lit(c)
            }
        };
        let quant = match pattern.get(i) {
            Some(b'+') => Quant::Plus,
            Some(b'*') => Quant::Star,
            Some(b'?') => Quant::Optional,
            _ => Quant::One,
        };
        if quant != Quant::One {
            i += 1;
        }
        out.push((class, quant));
    }
    out
}

fn match_here(items: &[(Class, Quant)], text: &[u8], pos: usize) -> Option<usize> {
    let Some(((class, quant), rest)) = items.split_first() else {
        return Some(pos);
    };
    let fits = |p: usize| p < text.len() && class.matches(text[p]);
    match quant {
        Quant::One => {
            if fits(pos) {
                match_here(rest, text, pos + 1)
            } else {
                None
            }
        }
        Quant::Optional => {
            if fits(pos)
                && let Some(end) = match_here(rest, text, pos + 1)
            {
                return Some(end);
            }
            match_here(rest, text, pos)
        }
        Quant::Plus | Quant::Star => {
            let mut n = 0;
            while fits(pos + n) {
                n += 1;
            }
            let least = usize::from(*quant == Quant::Plus);
            (least..=n)
                .rev()
                .find_map(|k| match_here(rest, text, pos + k))
        }
    }
}

fn match_here_rev(rev_items: &[(Class, Quant)], text: &[u8], pos: usize) -> Option<usize> {
    let Some(((class, quant), rest)) = rev_items.split_first() else {
        return Some(pos);
    };
    let fits = |p: usize| p > 0 && class.matches(text[p - 1]);
    match quant {
        Quant::One => {
            if fits(pos) {
                match_here_rev(rest, text, pos - 1)
            } else {
                None
            }
        }
        Quant::Optional => {
            if fits(pos)
                && let Some(start) = match_here_rev(rest, text, pos - 1)
            {
                return Some(start);
            }
            match_here_rev(rest, text, pos)
        }
        Quant::Plus | Quant::Star => {
            let mut n = 0;
            while fits(pos - n) {
                n += 1;
            }
            let least = usize::from(*quant == Quant::Plus);
            (least..=n)
                .rev()
                .find_map(|k| match_here_rev(rest, text, pos - k))
        }
    }
}

fn find(text: &[u8], items: &[(Class, Quant)], from: usize) -> Option<(usize, usize)> {
    (from..=text.len()).find_map(|start| match_here(items, text, start).map(|end| (start, end)))
}

fn find_occurrences(text: &str, needle: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = text[pos..].find(needle) {
        let abs = pos + rel;
        out.push(abs);
        pos = abs + text[abs..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

fn find_pattern_linear(bytes: &[u8], items: &[(Class, Quant)]) -> Option<usize> {
    let mut from = 0;
    while from <= bytes.len() {
        let Some((first, end)) = find(bytes, items, from) else {
            break;
        };
        // Java regex \b compares both sides, including non-word names.
        let last = end.checked_sub(1).map(|i| bytes[i]);
        if is_word(last) != is_word(bytes.get(end).copied()) {
            return Some(first);
        }
        from = first + 1;
    }
    None
}

fn is_word(b: Option<u8>) -> bool {
    b.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn quote(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push('%');
                out.push(b as char);
            }
        }
    }
    out
}

/// Earliest declaration start of `name` by pattern-group priority.
pub fn pattern_start(text: &str, name: &str, groups: &[Vec<String>]) -> Option<usize> {
    let bytes = text.as_bytes();
    let name_bytes = name.as_bytes();
    let quoted: Vec<u8> = quote(name).chars().map(|c| c as u32 as u8).collect();
    let occurrences = (!name_bytes.is_empty()).then(|| find_occurrences(text, name));

    for group in groups {
        let mut best: Option<usize> = None;
        for fmt in group {
            let fmt_bytes = fmt.as_bytes();
            let found = if let (Some(occs), Some(at)) = (
                occurrences.as_deref(),
                fmt_bytes.iter().position(|&b| b == b'@'),
            ) {
                if occs.is_empty() {
                    None
                } else {
                    let mut prefix_rev = compile(&fmt_bytes[..at]);
                    prefix_rev.reverse();
                    let mut suffix_pat = Vec::new();
                    for &b in &fmt_bytes[at + 1..] {
                        if b == b'@' {
                            suffix_pat.extend_from_slice(&quoted);
                        } else {
                            suffix_pat.push(b);
                        }
                    }
                    let suffix_items = compile(&suffix_pat);
                    let mut pat_best: Option<usize> = None;
                    for &occ in occs {
                        let after_name = occ + name_bytes.len();
                        let Some(end) = match_here(&suffix_items, bytes, after_name) else {
                            continue;
                        };
                        // Java regex \b compares both sides, including non-word names.
                        let last = end.checked_sub(1).map(|i| bytes[i]);
                        if is_word(last) == is_word(bytes.get(end).copied()) {
                            continue;
                        }
                        if let Some(first) = match_here_rev(&prefix_rev, bytes, occ) {
                            if pat_best.is_none_or(|b| first < b) {
                                pat_best = Some(first);
                            }
                            if prefix_rev.is_empty() {
                                break;
                            }
                        }
                    }
                    pat_best
                }
            } else {
                let mut pattern = Vec::new();
                for &b in fmt_bytes {
                    if b == b'@' {
                        pattern.extend_from_slice(&quoted);
                    } else {
                        pattern.push(b);
                    }
                }
                let items = compile(&pattern);
                find_pattern_linear(bytes, &items)
            };
            if let Some(first) = found
                && best.is_none_or(|b| first < b)
            {
                best = Some(first);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

pub fn line_number(text: &str, start: usize) -> usize {
    text.as_bytes()[..start]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

/// A file-backed language: declaration pattern groups by priority.
#[derive(Debug, Clone)]
pub struct FileSource {
    groups: Vec<Vec<String>>,
}

fn absolute(path: &str) -> bool {
    path.starts_with('/') || std::path::Path::new(path).is_absolute()
}

impl FileSource {
    pub fn locate(&self, ident: &Ident, files: &Files) -> Option<String> {
        let path = ident.file.as_deref().filter(|p| !p.is_empty())?;
        let mut path = path.to_owned();
        if let Some(root) = &files.root
            && !absolute(&path)
        {
            path = format!("{}/{path}", root.trim_end_matches(['/', '\\']));
        }
        (files.is_file)(&path).then_some(path)
    }

    pub fn start_line(&self, text: &str, ident: &Ident) -> Option<usize> {
        let name = ident.name.as_deref()?;
        pattern_start(text, name, &self.groups).map(|first| line_number(text, first))
    }
}

fn groups(items: &[&[&str]]) -> Vec<Vec<String>> {
    items
        .iter()
        .map(|g| g.iter().map(|s| s.to_string()).collect())
        .collect()
}

fn rust_source() -> FileSource {
    let public = ["pub%s+", "pub%([^)]*%)%s+"];
    let attribute = "#%[%s*tauri%s*::%s*command[^%]]*%]%s*";
    let kinds = ["struct", "enum", "trait", "type", "const", "static"];
    let mut attributed = vec![
        format!("{attribute}fn%s+@"),
        format!("{attribute}async%s+fn%s+@"),
    ];
    let (mut async_public, mut fn_public, mut types_public) = (vec![], vec![], vec![]);
    for prefix in public {
        attributed.push(format!("{attribute}{prefix}fn%s+@"));
        attributed.push(format!("{attribute}{prefix}async%s+fn%s+@"));
        async_public.push(format!("{prefix}async%s+fn%s+@"));
        fn_public.push(format!("{prefix}fn%s+@"));
        for kind in kinds {
            types_public.push(format!("{prefix}{kind}%s+@"));
        }
    }
    let types = kinds.iter().map(|k| format!("{k}%s+@")).collect();
    FileSource {
        groups: vec![
            attributed,
            async_public,
            fn_public,
            vec!["async%s+fn%s+@".into()],
            vec!["fn%s+@".into()],
            types_public,
            types,
        ],
    }
}

pub fn lookup(lang: &str) -> Option<FileSource> {
    Some(match lang {
        "lua" => FileSource {
            groups: groups(&[
                &["function%s+@:[A-Za-z_][%w_]*", "function%s+@"],
                &[
                    "local%s+function%s+@:[A-Za-z_][%w_]*",
                    "local%s+function%s+@",
                ],
                &["@%s*=%s*function"],
                &["local%s+@%s*=%s*function"],
            ]),
        },
        "python" => FileSource {
            groups: groups(&[&["async%s+def%s+@"], &["def%s+@"], &["class%s+@"]]),
        },
        "typescript" => FileSource {
            groups: groups(&[
                &["export%s+default%s+async%s+function%s+@"],
                &["export%s+async%s+function%s+@"],
                &["export%s+default%s+function%s+@"],
                &["export%s+function%s+@"],
                &["export%s+default%s+class%s+@"],
                &["export%s+class%s+@"],
                &["export%s+const%s+@"],
                &["export%s+let%s+@"],
                &["export%s+var%s+@"],
                &["export%s+enum%s+@"],
                &["async%s+function%s+@"],
                &["function%s+@"],
                &["class%s+@"],
                &["const%s+@", "let%s+@", "var%s+@"],
            ]),
        },
        "rust" => rust_source(),
        _ => return None,
    })
}

/// Open a module (no name: the whole file, no line) or a member (its
/// declaration line). None when the language, file or member is unknown.
pub fn member_source(ident: &Ident, files: &Files) -> Option<Opened> {
    let lang = ident.lang.as_deref()?;
    let language = lookup(lang)?;
    let path = language.locate(ident, files)?;
    let body = (files.read)(&path)?;
    let named = ident.name.as_deref().is_some_and(|n| !n.is_empty());
    let line = if named {
        Some(language.start_line(&body, ident)?)
    } else {
        None
    };
    let shown = files
        .root
        .as_deref()
        .and_then(|r| std::path::Path::new(&path).strip_prefix(r).ok())
        .map_or_else(|| path.clone(), |p| p.to_string_lossy().into_owned());
    let title = if named {
        format!("{shown}:{}", line.unwrap_or(1))
    } else {
        shown
    };
    Some(Opened {
        file: path,
        body,
        line,
        lang: Some(lang.to_string()),
        title,
    })
}

/// One numbered source row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub number: usize,
    pub text: String,
    pub marker: Option<RowMarker>,
}

/// Split a body into rows (CR trimmed); a trailing newline leaves an empty
/// last row, as the LOVE window shows.
pub fn rows(body: &str, line: Option<usize>) -> Vec<Row> {
    body.split('\n')
        .enumerate()
        .map(|(i, text)| Row {
            number: i + 1,
            text: text.strip_suffix('\r').unwrap_or(text).to_string(),
            marker: (Some(i + 1) == line).then(theme::row_marker),
        })
        .collect()
}

fn char_size(b: u8) -> usize {
    if b < 128 {
        1
    } else if b < 224 {
        2
    } else if b < 240 {
        3
    } else {
        4
    }
}

pub fn display(text: &str) -> String {
    text.replace('\t', "  ")
}

/// A colored run of one display line.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    /// `keyword`, `string`, `comment` or `ink`.
    pub kind: &'static str,
}

const KEYWORDS: &str = "and break do else elseif end false for function if in local nil not or repeat return then true until while class def elif except finally from import lambda None pass raise try with yield async await as const export extends interface let new public private static this throw var void fn impl match mod mut pub self struct trait use enum where loop move ref unsafe";

pub fn tokens(text: &str, lang: &str) -> Vec<Run> {
    tokens_bounded(text, lang, usize::MAX).unwrap_or_default()
}

/// The resident refuses a line before allocating more than `max_runs` runs.
/// The native caller keeps the same unlimited presentation through `tokens`.
pub fn tokens_bounded(text: &str, lang: &str, max_runs: usize) -> Option<Vec<Run>> {
    let bytes = text.as_bytes();
    let mut out: Vec<Run> = Vec::new();
    let mut i = 0;
    let mut emit = |from: usize, to: usize, kind: &'static str| {
        if kind == "ink"
            && let Some(last) = out.last_mut()
            && last.kind == "ink"
        {
            last.text
                .push_str(&String::from_utf8_lossy(&bytes[from..to]));
            return Some(());
        }
        if out.len() >= max_runs {
            return None;
        }
        out.push(Run {
            text: String::from_utf8_lossy(&bytes[from..to]).into_owned(),
            kind,
        });
        Some(())
    };
    while i < bytes.len() {
        let rest = &bytes[i..];
        let ch = bytes[i];
        let comment = (lang == "lua" && rest.starts_with(b"--"))
            || (lang == "python" && ch == b'#')
            || ((lang == "rust" || lang == "typescript") && rest.starts_with(b"//"));
        if comment {
            emit(i, bytes.len(), "comment")?;
            i = bytes.len();
        } else if matches!(ch, b'"' | b'\'' | b'`') {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                } else if bytes[j] == ch {
                    j += 1;
                    break;
                } else {
                    j += 1;
                }
            }
            let end = j.min(bytes.len());
            emit(i, end, "string")?;
            i = end;
        } else if ch.is_ascii_alphabetic() || ch == b'_' || ch >= 128 {
            let mut j = i;
            while j < bytes.len() {
                let b = bytes[j];
                if !(b.is_ascii_alphanumeric() || b == b'_') && b < 128 {
                    break;
                }
                j += char_size(b);
            }
            let j = j.min(bytes.len());
            let word = &text[i..j];
            let kind = if KEYWORDS.split(' ').any(|k| k == word) {
                "keyword"
            } else {
                "ink"
            };
            emit(i, j, kind)?;
            i = j;
        } else {
            emit(i, i + 1, "ink")?;
            i += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod bounded_token_tests {
    use super::*;

    #[test]
    fn coalesces_adjacent_ink_and_refuses_excess_runs() {
        let coalesced = tokens_bounded(&";".repeat(513), "rust", 512).unwrap();
        assert_eq!(coalesced.len(), 1);
        assert_eq!(coalesced[0].kind, "ink");
        assert_eq!(coalesced[0].text.len(), 513);

        let mixed = tokens("foo(bar, baz);", "rust");
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].kind, "ink");
        assert_eq!(mixed[0].text, "foo(bar, baz);");

        // Alternating keyword + ink produces 2 runs per repetition.
        assert_eq!(
            tokens_bounded(&"fn ".repeat(256), "rust", 512)
                .unwrap()
                .len(),
            512
        );
        assert!(tokens_bounded(&"fn ".repeat(257), "rust", 512).is_none());
    }

    #[test]
    fn anchored_pattern_start_matches_all_languages_and_large_files() {
        // Multi-line Rust attribute, pub(crate), Lua method & assignment, Python, TypeScript.
        let rust = "#[tauri::command]\npub(crate) async fn target_fn() {}\nfn other() {}\n";
        let rust_src = lookup("rust").unwrap();
        assert_eq!(
            rust_src.start_line(
                rust,
                &Ident {
                    name: Some("target_fn".into()),
                    ..Ident::default()
                }
            ),
            Some(1)
        );
        let lua = "local helper = function() end\nfunction M:run() end\n";
        let lua_src = lookup("lua").unwrap();
        assert_eq!(
            lua_src.start_line(
                lua,
                &Ident {
                    name: Some("helper".into()),
                    ..Ident::default()
                }
            ),
            Some(1)
        );
        assert_eq!(
            lua_src.start_line(
                lua,
                &Ident {
                    name: Some("M".into()),
                    ..Ident::default()
                }
            ),
            Some(2)
        );
        let py = "class Widget:\n    async def render(self):\n        pass\n";
        let py_src = lookup("python").unwrap();
        assert_eq!(
            py_src.start_line(
                py,
                &Ident {
                    name: Some("render".into()),
                    ..Ident::default()
                }
            ),
            Some(2)
        );
        let ts = "export const alpha = 1;\nexport async function beta() {}\n";
        let ts_src = lookup("typescript").unwrap();
        assert_eq!(
            ts_src.start_line(
                ts,
                &Ident {
                    name: Some("beta".into()),
                    ..Ident::default()
                }
            ),
            Some(2)
        );

        // Large 20,000-line file with target near EOF.
        let mut large = String::with_capacity(1_200_000);
        for i in 0..19_999 {
            large.push_str(&format!(
                "pub fn filler_fn_{i}(x: usize) -> usize {{ x + 1 }}\n"
            ));
        }
        large.push_str("pub fn near_eof_target() {}\n");
        assert_eq!(
            rust_src.start_line(
                &large,
                &Ident {
                    name: Some("near_eof_target".into()),
                    ..Ident::default()
                }
            ),
            Some(20_000)
        );
    }

    #[test]
    fn bounded_runs_preserve_unicode_and_native_tokens() {
        let text = "pub fn 中文() { // 注释";
        let expected = vec![
            Run {
                text: "pub".into(),
                kind: "keyword",
            },
            Run {
                text: " ".into(),
                kind: "ink",
            },
            Run {
                text: "fn".into(),
                kind: "keyword",
            },
            Run {
                text: " 中文() { ".into(),
                kind: "ink",
            },
            Run {
                text: "// 注释".into(),
                kind: "comment",
            },
        ];
        assert_eq!(tokens_bounded(text, "rust", 512).unwrap(), expected);
        assert_eq!(tokens(text, "rust"), expected);
        assert!(tokens_bounded("x", "rust", 0).is_none());
        assert_eq!(tokens_bounded("", "rust", 0), Some(vec![]));
    }

    #[test]
    fn locates_windows_drive_or_rooted_paths_and_opens_member_once() {
        let reads = std::cell::Cell::new(0usize);
        let win_abs = r"C:\repo\src\lib.rs";
        let files = Files {
            root: Some(r"C:\repo\".into()),
            read: &|_| {
                reads.set(reads.get() + 1);
                Some("pub fn target_fn() {}\n".into())
            },
            is_file: &|p| p == win_abs || p == "C:\\repo/src/rel.rs",
        };
        let abs_ident = Ident {
            lang: Some("rust".into()),
            file: Some(win_abs.into()),
            ns: None,
            name: Some("target_fn".into()),
        };
        let opened = member_source(&abs_ident, &files).unwrap();
        assert_eq!(opened.file, win_abs);
        assert_eq!(opened.line, Some(1));
        assert_eq!(reads.get(), 1);

        let rel_ident = Ident {
            file: Some("src/rel.rs".into()),
            ..abs_ident
        };
        let rel_opened = member_source(&rel_ident, &files).unwrap();
        assert_eq!(rel_opened.line, Some(1));
    }
}
