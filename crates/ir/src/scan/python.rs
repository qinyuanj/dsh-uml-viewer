use edn::Value;

use crate::scan::{self, Scanner, SourceFile, ident, in_hole, parent, strip_spaces};
use crate::text::{self, at, is_alpha_, is_space, is_word, trim};
use crate::value::get_truthy as get;
use edn::record::{record, seq};

fn flags(s: &[u8], i: usize) -> Option<(bool, bool)> {
    let q = at(s, i)?;
    if q != b'"' && q != b'\'' {
        return None;
    }
    let mut raw = false;
    let mut f = false;
    let mut j = i as i64 - 1;
    while j > 0
        && matches!(at(s, j as usize), Some(c) if matches!(c, b'r' | b'R' | b'u' | b'U' | b'b' | b'B' | b'f' | b'F' | b't' | b'T'))
    {
        let c = at(s, j as usize).unwrap().to_ascii_lowercase();
        raw = raw || c == b'r';
        f = f || c == b'f' || c == b't';
        j -= 1;
    }
    if j == 0 || !ident(at(s, j as usize)) {
        return Some((raw, f));
    }
    // Outside a string every quote opens one. A word glued to it that is
    // not all prefix letters is a name or keyword before a plain string:
    // `return"x"`, `x or"y"`, `if"z" in w`.
    Some((false, false))
}

fn skip_string(s: &[u8], i: usize) -> Option<usize> {
    let (raw, f) = flags(s, i)?;
    let q = at(s, i).unwrap();
    let len = if at(s, i + 1) == Some(q) && at(s, i + 2) == Some(q) {
        3
    } else {
        1
    };
    let mut j = i + len;
    let mut depth = 0i64;
    while j <= s.len() {
        let c = at(s, j).unwrap();
        let n = at(s, j + 1);
        if c == b'\\' && j < s.len() && (!raw || n == Some(q)) {
            j += 2;
        } else if f && (c == b'{' || c == b'}') {
            if n == Some(c) {
                // `{{`/`}}` are literal braces.
                j += 2;
            } else if c == b'{' {
                depth += 1;
                j += 1;
            } else if depth > 0 {
                depth -= 1;
                j += 1;
            } else {
                j += 1;
            }
        } else if depth > 0 && (c == b'"' || c == b'\'') {
            j = skip_string(s, j).unwrap_or(j + 1);
        } else if depth == 0 && (1..=len).all(|k| at(s, j + k - 1) == Some(q)) {
            return Some(j + len);
        } else {
            j += 1;
        }
    }
    Some(s.len() + 1)
}

fn mask(s: &[u8]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut holes = Vec::new();
    let mut i = 1;
    while i <= s.len() {
        if at(s, i) == Some(b'#') {
            let j = text::find_plain(s, b"\n", i).unwrap_or(s.len() + 1);
            out.extend(std::iter::repeat_n(b' ', j - i));
            i = j;
        } else if let Some(j) = skip_string(s, i) {
            out.extend_from_slice(&s[i - 1..j - 1]);
            holes.push((i, j));
            i = j;
        } else {
            out.push(at(s, i).unwrap());
            i += 1;
        }
    }
    (out, holes)
}

fn continuation(s: &[u8], i: usize) -> usize {
    match (at(s, i), at(s, i + 1), at(s, i + 2)) {
        (Some(b'\\'), Some(b'\n'), _) => 2,
        (Some(b'\\'), Some(b'\r'), Some(b'\n')) => 3,
        _ => 0,
    }
}

fn statement_end(s: &[u8], mut i: usize, import: bool) -> usize {
    let (mut p, mut b, mut c) = (0i64, 0i64, 0i64);
    while i <= s.len() {
        let x = at(s, i).unwrap();
        if continuation(s, i) > 0 {
            i += continuation(s, i);
        } else if (x == b'\n' && p == 0 && b == 0 && c == 0) || (import && x == b';') {
            return i;
        } else {
            match x {
                b'(' => p += 1,
                b')' => p = (p - 1).max(0),
                b'[' => b += 1,
                b']' => b = (b - 1).max(0),
                b'{' => c += 1,
                b'}' => c = (c - 1).max(0),
                _ => {}
            }
            i += 1;
        }
    }
    s.len() + 1
}

fn parse_part(part: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let dotted = |s: &[u8]| -> Option<usize> {
        if !s.first().is_some_and(|&c| is_alpha_(c)) {
            return None;
        }
        Some(s.iter().take_while(|&&c| is_word(c) || c == b'.').count())
    };
    let plain = |s: &[u8]| -> Option<usize> {
        if !s.first().is_some_and(|&c| is_alpha_(c)) {
            return None;
        }
        Some(s.iter().take_while(|&&c| is_word(c)).count())
    };
    if let Some(len) = dotted(part) {
        let rest = &part[len..];
        let spaces = rest.iter().take_while(|&&c| is_space(c)).count();
        if spaces > 0
            && let Some(after) = rest[spaces..].strip_prefix(b"as")
        {
            let spaces2 = after.iter().take_while(|&&c| is_space(c)).count();
            if spaces2 > 0 {
                let rest2 = &after[spaces2..];
                if let Some(blen) = plain(rest2)
                    && blen == rest2.len()
                {
                    return Some((part[..len].to_vec(), Some(rest2[..blen].to_vec())));
                }
            }
        }
        if len == part.len() {
            return Some((part[..len].to_vec(), None));
        }
    }
    None
}

fn parts(s: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    let cleaned: Vec<u8> = s
        .iter()
        .map(|&c| if c == b'(' || c == b')' { b' ' } else { c })
        .collect();
    for part in cleaned.split(|&c| c == b',') {
        let part = trim(part);
        if part.is_empty() {
            continue;
        }
        if let Some((name, bind)) = parse_part(part) {
            let alias = bind.is_some();
            let bind = bind.unwrap_or_else(|| {
                let first = name.iter().take_while(|&&c| c != b'.').count();
                name[..first].to_vec()
            });
            out.push(record(vec![
                ("name", Value::String(text::text(&name))),
                ("bind", Value::String(text::text(&bind))),
                ("alias", Value::Bool(alias)),
            ]));
        }
    }
    out
}

fn collapse(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 1;
    while i <= s.len() {
        let skip = continuation(s, i);
        if skip > 0 || is_space(s[i - 1]) {
            if out.last() != Some(&b' ') {
                out.push(b' ');
            }
        } else {
            out.push(s[i - 1]);
        }
        i += skip.max(1);
    }
    out
}

fn parse_import(s: &[u8]) -> Option<Value> {
    let collapsed = collapse(s);
    let s = trim(&collapsed);
    if s.starts_with(b"from ") {
        let rest = &s[5..];
        let path_end = rest.iter().position(|&c| c == b' ')?;
        let path = &rest[..path_end];
        let rest = strip_spaces(&rest[path_end..]);
        let rest = rest.strip_prefix(b"import")?;
        let names = strip_spaces(rest);
        if names.is_empty() {
            return None;
        }
        let dots = path.iter().take_while(|&&c| c == b'.').count();
        let module = &path[dots..];
        let valid = module.is_empty()
            || (module.first().is_some_and(|&c| is_alpha_(c))
                && module.iter().all(|&c| is_word(c) || c == b'.'));
        if valid {
            return Some(record(vec![
                ("kind", Value::keyword("from")),
                ("dots", Value::Integer(dots as i64)),
                (
                    "module",
                    if module.is_empty() {
                        Value::Nil
                    } else {
                        Value::String(text::text(module))
                    },
                ),
                ("names", Value::Vector(parts(names))),
            ]));
        }
        return None;
    }
    if s.starts_with(b"import ") {
        return Some(record(vec![
            ("kind", Value::keyword("import")),
            ("modules", Value::Vector(parts(&s[7..]))),
        ]));
    }
    None
}

pub fn read_module(source: &[u8]) -> Value {
    // A UTF-8 BOM is not text: line 1 starts after it.
    let source = source.strip_prefix(b"\xef\xbb\xbf").unwrap_or(source);
    let (text, holes) = mask(source);
    let mut imports = Vec::new();
    let mut defs = Vec::new();
    let mut i = 1;
    while i <= text.len() {
        let word_len = text[i - 1..]
            .iter()
            .take_while(|&&c| c.is_ascii_alphabetic())
            .count();
        let word = &text[i - 1..i - 1 + word_len];
        if (word == b"from" || word == b"import")
            && !ident(at(&text, i.wrapping_sub(1)))
            && !ident(at(&text, i + word_len))
            && !in_hole(&holes, i)
            && statement_is_clean(&text, i)
        {
            let finish = statement_end(&text, i, true);
            if let Some(imp) = parse_import(&text[i - 1..finish - 1]) {
                imports.push(imp);
            }
            i = finish;
        } else {
            i += 1;
        }
    }
    let mut i = 1;
    while i <= text.len() {
        let line_len = text[i - 1..]
            .iter()
            .position(|&c| c == b'\n')
            .unwrap_or(text.len() - i + 1);
        let line = &text[i - 1..i - 1 + line_len];
        let name = match_def_name(line, b"async", true)
            .or_else(|| match_def_name(line, b"def", false))
            .or_else(|| match_def_name(line, b"class", false));
        if let Some(name) = name
            && name.first() != Some(&b'_')
            && !in_hole(&holes, i)
        {
            let end = statement_end(&text, i, false);
            let header = collapse(&text[i - 1..end - 1]);
            if line.starts_with(b"class") {
                let body = match_class_bases(&header);
                let mut bases = Vec::new();
                if let Some(body) = &body {
                    for part in top_level_parts(body) {
                        if let Some(base) = base_name(trim(part)) {
                            bases.push(Value::String(text::text(base)));
                        }
                    }
                }
                defs.push(record(vec![
                    ("name", Value::String(text::text(&name))),
                    ("kind", Value::keyword("class")),
                    (
                        "bases",
                        body.map(|_| Value::Vector(bases)).unwrap_or(Value::Nil),
                    ),
                ]));
            } else {
                defs.push(record(vec![
                    ("name", Value::String(text::text(&name))),
                    ("kind", Value::keyword("function")),
                    (
                        "return",
                        match_return(&header)
                            .map(Value::String)
                            .unwrap_or(Value::Nil),
                    ),
                ]));
            }
        }
        i += line_len + 1;
    }
    record(vec![
        ("imports", Value::Vector(imports)),
        ("defs", Value::Vector(defs)),
    ])
}

fn statement_is_clean(text: &[u8], i: usize) -> bool {
    let before = &text[..i - 1];
    let start = before
        .iter()
        .rposition(|&c| c == b'\n' || c == b';' || c == b':')
        .map_or(0, |p| p + 1);
    before[start..].iter().all(|&c| is_space(c))
}

fn match_def_name(line: &[u8], word: &[u8], async_def: bool) -> Option<Vec<u8>> {
    let rest = line.strip_prefix(word)?;
    let spaces = rest
        .iter()
        .take_while(|&&c| c == b' ' || c == b'\t')
        .count();
    if spaces == 0 {
        return None;
    }
    let rest = &rest[spaces..];
    let rest = if async_def {
        let rest = rest.strip_prefix(b"def")?;
        let spaces = rest
            .iter()
            .take_while(|&&c| c == b' ' || c == b'\t')
            .count();
        if spaces == 0 {
            return None;
        }
        &rest[spaces..]
    } else {
        rest
    };
    if !rest.first().is_some_and(|&c| is_alpha_(c)) {
        return None;
    }
    let len = rest.iter().take_while(|&&c| is_word(c)).count();
    Some(rest[..len].to_vec())
}

fn match_class_bases(header: &[u8]) -> Option<Vec<u8>> {
    let open = header.iter().position(|&c| c == b'(')?;
    let mut depth = 0i64;
    let close = header[open..]
        .iter()
        .position(|&c| {
            match c {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map(|p| open + p)?;
    let rest = strip_spaces(&header[close + 1..]);
    if rest.first() == Some(&b':') {
        Some(header[open + 1..close].to_vec())
    } else {
        None
    }
}

fn top_level_parts(body: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i64, 0);
    for (k, &c) in body.iter().enumerate() {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(&body[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    parts
}

fn base_name(part: &[u8]) -> Option<&[u8]> {
    let len = dotted_len(part)?;
    let (name, rest) = part.split_at(len);
    let rest = strip_spaces(rest);
    // Only a leading `name =` is a keyword; an `=` in a subscript is not
    // (`User[Literal["a=b"]]`, `User[Annotated[int, Field(gt=0)]]`).
    if let Some(value) = rest.strip_prefix(b"=") {
        let value = trim(value);
        let abc = dotted_len(value) == Some(value.len()) && name_tail(value) == b"ABCMeta";
        return (name == b"metaclass" && abc).then_some(value);
    }
    if rest.is_empty() {
        return Some(name);
    }
    let subscript = rest.first() == Some(&b'[') && rest.last() == Some(&b']');
    (subscript && name_tail(name) != b"Generic").then_some(name)
}

fn dotted_len(s: &[u8]) -> Option<usize> {
    s.first()
        .is_some_and(|&c| is_alpha_(c))
        .then(|| s.iter().take_while(|&&c| is_word(c) || c == b'.').count())
}

fn name_tail(name: &[u8]) -> &[u8] {
    name.rsplit(|&c| c == b'.').next().unwrap_or(name)
}

fn match_return(header: &[u8]) -> Option<String> {
    let mut search = 0;
    while let Some(off) = header[search.min(header.len())..]
        .iter()
        .position(|&c| c == b')')
    {
        let p = search + off;
        let rest = strip_spaces(&header[p + 1..]);
        if let Some(rest) = rest.strip_prefix(b"->") {
            let rest = strip_spaces(rest);
            if rest.first().is_some_and(|&c| is_alpha_(c)) {
                let len = rest.iter().take_while(|&&c| is_word(c)).count();
                let after = strip_spaces(&rest[len..]);
                if after.first() == Some(&b':') {
                    return Some(text::text(&rest[..len]));
                }
            }
        }
        search = p + 1;
    }
    None
}

const SKIP_DIRS: &[&str] = &[
    "__pycache__",
    "venv",
    "site-packages",
    "dist",
    "build",
    "node_modules",
    "tests",
    "__pypackages__",
];

fn accepts_directory(relative: &str) -> bool {
    for dir in relative.split('/') {
        if dir.is_empty() {
            continue;
        }
        if dir.starts_with('.') || SKIP_DIRS.contains(&dir) {
            return false;
        }
    }
    true
}

fn accepts(relative: &str) -> bool {
    let name = relative.rsplit('/').next().unwrap_or("");
    if !name.ends_with(".py")
        || name == "conftest.py"
        || is_test_file(name, "test_", ".py")
        || is_test_file(name, "", "_test.py")
        || is_test_file(name, "", "_tests.py")
    {
        return false;
    }
    let dir = relative.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    accepts_directory(dir)
}

fn is_test_file(name: &str, prefix: &str, suffix: &str) -> bool {
    name.len() > prefix.len() + suffix.len() && name.starts_with(prefix) && name.ends_with(suffix)
}

fn join(a: &str, b: &str) -> String {
    if b.is_empty() {
        return a.to_owned();
    }
    if a.is_empty() {
        return b.to_owned();
    }
    format!("{a}.{b}")
}

fn marker(s: &str) -> bool {
    let n = s.rsplit('.').next().unwrap_or(s);
    n == "Protocol" || n == "ABC" || n == "ABCMeta"
}

pub struct PythonScanner;

pub static SCANNER: PythonScanner = PythonScanner;

enum Hit {
    Id {
        id: Value,
        bind: Option<String>,
        path: Option<String>,
    },
    Bind {
        bind: String,
        id: Value,
    },
    Foreign(String),
}

impl Scanner for PythonScanner {
    fn accepts(&self, relative: &str, _opts: &Value) -> bool {
        accepts(relative)
    }

    fn accepts_directory(&self, relative: &str, _opts: &Value) -> bool {
        accepts_directory(relative)
    }

    fn scan(
        &self,
        root: &str,
        opts: &Value,
        files: &[SourceFile],
        cwd: &str,
    ) -> Result<Value, String> {
        let (prefix, ns_prefix) = scan::prefixes(opts, "app");
        let sorted = scan::sorted_files(files, root, accepts);
        struct Meta {
            file_path: String,
            source: Vec<u8>,
            ns: String,
            id: Value,
            init: bool,
        }
        let mut metas = Vec::new();
        let mut by_ns: Vec<(String, Value)> = Vec::new();
        let mut by_rel: Vec<(String, Value)> = Vec::new();
        for f in &sorted {
            let mut rel = scan::relative_path(&f.path, root);
            rel = rel.strip_suffix(".py").unwrap_or(&rel).to_owned();
            if rel == "__init__" {
                rel = String::new();
            } else if let Some(stripped) = rel.strip_suffix("/__init__") {
                rel = stripped.to_owned();
            }
            let rel = rel.replace('/', ".");
            let ns = if rel == ns_prefix || rel.starts_with(&format!("{ns_prefix}.")) {
                rel.clone()
            } else {
                scan::ns_join(&ns_prefix, &rel)
            };
            let id = scan::id_of(&ns, Some(&Value::String(prefix.clone())));
            let init = f.path.ends_with("/__init__.py");
            by_ns.push((ns.clone(), id.clone()));
            if !rel.is_empty() {
                by_rel.push((rel, id.clone()));
            }
            metas.push(Meta {
                file_path: f.path.clone(),
                source: f.source.clone(),
                ns,
                id,
                init,
            });
        }
        let exact = |s: &str| -> Option<Value> {
            if s.is_empty() {
                return None;
            }
            by_ns
                .iter()
                .find(|(n, _)| n == s)
                .or_else(|| by_rel.iter().find(|(n, _)| n == s))
                .map(|(_, id)| id.clone())
        };
        let mut classes = Vec::new();
        let mut edges: Vec<Value> = Vec::new();
        let mut foreigns: Vec<Value> = Vec::new();
        let project: std::collections::HashSet<String> = metas
            .iter()
            .map(|m| match &m.id {
                Value::Keyword(n) => n.clone(),
                _ => String::new(),
            })
            .collect();
        for m in &metas {
            let surface = read_module(&m.source);
            let mut hits: Vec<Hit> = Vec::new();
            let package = if m.init {
                m.ns.clone()
            } else {
                parent(&m.ns).unwrap_or("").to_owned()
            };
            for imp in seq(get(&surface, "imports")) {
                if get(imp, "kind") == Some(&Value::keyword("import")) {
                    for part in seq(get(imp, "modules")) {
                        let n = match get(part, "name") {
                            Some(Value::String(s)) => s.clone(),
                            _ => continue,
                        };
                        let bind = match get(part, "bind") {
                            Some(Value::String(s)) => Some(s.clone()),
                            _ => None,
                        };
                        // `import a.b.c` binds `a`, not `a.b.c`, and loads
                        // `a.b` too: each package on the path names its own
                        // `X` (`a.X`, `a.b.X`); `a.b.c.X` resolves by path.
                        // `import a.b as a` binds `a.b` alone.
                        let packages: Vec<String> = if get(part, "alias").is_some() {
                            Vec::new()
                        } else {
                            n.match_indices('.')
                                .map(|(k, _)| n[..k].to_owned())
                                .collect()
                        };
                        match exact(&n) {
                            Some(id) => hits.push(Hit::Id {
                                id,
                                bind: if packages.is_empty() { bind } else { None },
                                path: Some(n),
                            }),
                            None => hits.push(Hit::Foreign(n)),
                        }
                        for package in packages {
                            if let Some(id) = exact(&package) {
                                hits.push(Hit::Bind { bind: package, id });
                            }
                        }
                    }
                } else {
                    let dots = match get(imp, "dots") {
                        Some(Value::Integer(d)) => *d as usize,
                        _ => 0,
                    };
                    let module = match get(imp, "module") {
                        Some(Value::String(s)) => Some(s.clone()),
                        _ => None,
                    };
                    let mut rootmod = module.clone();
                    if dots > 0 {
                        let mut rm = Some(package.clone());
                        let mut left = dots - 1;
                        while left > 0 {
                            match rm.as_deref() {
                                Some("") | None => {
                                    rm = None;
                                    break;
                                }
                                Some(current) => {
                                    rm = Some(parent(current).unwrap_or("").to_owned());
                                }
                            }
                            left -= 1;
                        }
                        rootmod = rm.map(|rm| join(&rm, module.as_deref().unwrap_or("")));
                    }
                    if let Some(rootmod) = rootmod {
                        let relative_only = dots > 0 && module.as_deref().is_none_or(str::is_empty);
                        let rootid = exact(&rootmod);
                        let mut found = false;
                        for part in seq(get(imp, "names")) {
                            let name = match get(part, "name") {
                                Some(Value::String(s)) => s.clone(),
                                _ => continue,
                            };
                            let bind = match get(part, "bind") {
                                Some(Value::String(s)) => Some(s.clone()),
                                _ => None,
                            };
                            // `from . import db` names the package's own `db`, like
                            // `from app import db` does.
                            let id = exact(&join(&rootmod, &name)).or_else(|| rootid.clone());
                            if let Some(id) = id {
                                hits.push(Hit::Id {
                                    id,
                                    bind,
                                    path: None,
                                });
                                found = true;
                            }
                        }
                        if !found {
                            if let Some(rootid) = rootid {
                                hits.push(Hit::Id {
                                    id: rootid,
                                    bind: None,
                                    path: None,
                                });
                            } else if !rootmod.is_empty() && !relative_only {
                                // A package with no `__init__.py` is no module
                                // and no foreign library either.
                                hits.push(Hit::Foreign(rootmod));
                            }
                        }
                    }
                }
            }
            let mut bindings: Vec<(String, Value)> = Vec::new();
            let mut paths: Vec<(String, Value)> = Vec::new();
            let mut requires: Vec<Value> = Vec::new();
            let mut external: Vec<Value> = Vec::new();
            for h in &hits {
                match h {
                    Hit::Id { id, bind, path } => {
                        if let Some(bind) = bind {
                            bindings.retain(|(k, _)| k != bind);
                            bindings.push((bind.clone(), id.clone()));
                        }
                        if let Some(path) = path {
                            paths.retain(|(k, _)| k != path);
                            paths.push((path.clone(), id.clone()));
                        }
                        if !requires.contains(id) {
                            requires.push(id.clone());
                        }
                    }
                    Hit::Bind { bind, id } => {
                        bindings.retain(|(k, _)| k != bind);
                        bindings.push((bind.clone(), id.clone()));
                    }
                    Hit::Foreign(name) => {
                        let foreign = Value::keyword(name);
                        if !external.contains(&foreign) {
                            external.push(foreign.clone());
                        }
                        if !foreigns.contains(&foreign) {
                            foreigns.push(foreign);
                        }
                    }
                }
            }
            let target = |expr: &str| -> Option<Value> {
                if let Some((_, id)) = bindings.iter().find(|(k, _)| k == expr) {
                    return Some(id.clone());
                }
                if let Some((_, id)) = paths.iter().find(|(k, _)| k == expr) {
                    return Some(id.clone());
                }
                let mut p = parent(expr);
                while let Some(current) = p {
                    if let Some((_, id)) = paths.iter().find(|(k, _)| k == current) {
                        return Some(id.clone());
                    }
                    if let Some((_, id)) = bindings.iter().find(|(k, _)| k == current) {
                        return Some(id.clone());
                    }
                    p = parent(current);
                }
                None
            };
            let mut inherits: Vec<Value> = Vec::new();
            let mut impls: Vec<Value> = Vec::new();
            let mut ops: Vec<Value> = Vec::new();
            let mut class_count = 0;
            let mut interface = true;
            for d in seq(get(&surface, "defs")) {
                let n = get(d, "name").cloned().unwrap_or(Value::Nil);
                ops.push(record(vec![("name", n.clone()), ("text", n)]));
                if get(d, "kind") == Some(&Value::keyword("function")) {
                    interface = false;
                } else {
                    class_count += 1;
                    let bases = seq(get(d, "bases"));
                    if bases.is_empty() {
                        interface = false;
                    }
                    for base in bases {
                        if let Value::String(base) = base
                            && !marker(base)
                        {
                            interface = false;
                        }
                    }
                }
                for base in seq(get(d, "bases")) {
                    if let Value::String(base) = base
                        && let Some(id) = target(base)
                    {
                        let group = if marker(base) {
                            &mut impls
                        } else {
                            &mut inherits
                        };
                        if !group.contains(&id) {
                            group.push(id);
                        }
                    }
                }
            }
            for d in seq(get(&surface, "defs")) {
                if let Some(Value::String(ret)) = get(d, "return")
                    && let Some((_, id)) = bindings.iter().find(|(k, _)| k == ret)
                    && !impls.contains(id)
                {
                    impls.push(id.clone());
                }
            }
            let mut c = scan::class_record(
                &m.id,
                &m.ns,
                scan::module_name(&m.id),
                "python",
                scan::relative_path(&m.file_path, cwd),
            );
            if !ops.is_empty() {
                edn::record::put(&mut c, "ops", Value::Vector(ops));
            }
            if class_count > 0 && interface {
                edn::record::put(&mut c, "stereotype", Value::keyword("interface"));
            }
            classes.push(c);
            for (group, kind) in [
                (&impls, "implements"),
                (&inherits, "inheritance"),
                (&requires, "dependency"),
                (&external, "dependency"),
            ] {
                for to in group {
                    scan::push_edge(&mut edges, &m.id, to.clone(), kind);
                }
            }
        }
        for id in foreigns {
            let name = match &id {
                Value::Keyword(n) => n.clone(),
                _ => String::new(),
            };
            if !project.contains(&name) {
                classes.push(scan::foreign_class(&id));
            }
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
    use crate::value::id_name;

    #[test]
    fn relative_imports_protocol_interfaces_subscripted_bases_and_bom() {
        let files: Vec<SourceFile> = [
            ("app/__init__.py", ""),
            ("app/proto.py", "from typing import Protocol\nclass Store(Protocol):\n    pass\n"),
            ("app/base.py", "class Repo:\n    pass\n"),
            ("app/impl.py", "\u{feff}from .base import Repo\r\nfrom . import proto\r\nclass UserRepo(Repo[int]):\r\n    def get(self) -> proto.Store:\r\n        pass\r\n"),
        ]
        .iter()
        .map(|(p, s)| SourceFile { path: format!("/p/src/{p}"), source: s.as_bytes().to_vec() })
        .collect();
        let opts = record(vec![("prefix", Value::String("app".into()))]);
        let g = SCANNER.scan("/p/src", &opts, &files, "/p").unwrap();
        let proto = seq(get(&g, "classes"))
            .iter()
            .find(|c| id_name(get(c, "id").unwrap()) == "proto")
            .unwrap();
        assert_eq!(Some(&Value::keyword("interface")), get(proto, "stereotype"));
        let edges: Vec<String> = seq(get(&g, "edges"))
            .iter()
            .map(|e| {
                format!(
                    "{} -> {} {}",
                    id_name(get(e, "from").unwrap()),
                    id_name(get(e, "to").unwrap()),
                    id_name(get(e, "kind").unwrap())
                )
            })
            .collect();
        assert!(
            edges.contains(&"impl -> base inheritance".into()),
            "{edges:?}"
        );
        assert!(
            edges.contains(&"impl -> proto dependency".into()),
            "{edges:?}"
        );
    }
}
