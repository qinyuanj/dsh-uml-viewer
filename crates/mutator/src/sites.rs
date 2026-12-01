use quality_core::functions::functions_in_file;
use quality_core::grammar::{Grammar, text};
use quality_core::language::{Language, language_of};
use quality_core::paths::{posix, resolve};
use quality_core::serde_json::{self, Value};
use quality_core::sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub file: String,
    pub namespace: String,
    pub form_id: String,
    pub name: String,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub mutant: String,
    pub category: String,
    pub mutation_id: String,
}
impl Site {
    pub fn description(&self) -> String {
        if self.mutant.is_empty() {
            format!("delete {}", self.original)
        } else {
            format!("{} -> {}", self.original, self.mutant)
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub id: String,
    pub namespace: String,
    pub name: String,
    pub private: bool,
    pub file: String,
    pub line: usize,
    pub end_line: usize,
    pub digest: String,
    pub killed: usize,
    pub survived: usize,
    pub uncovered: usize,
    pub sites: usize,
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn lines(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = 0;
    let mut chars = source.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if matches!(
            ch,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            found.push(&source[start..at]);
            start = at + ch.len_utf8();
            if ch == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                let (at, _) = chars.next().unwrap();
                start = at + 1;
            }
        }
    }
    if start < source.len() {
        found.push(&source[start..]);
    }
    found
}
pub fn digest(source: &str, start: usize, end: usize) -> String {
    let selected: Vec<_> = lines(source)
        .into_iter()
        .skip(start.saturating_sub(1))
        .take(end.saturating_sub(start) + 1)
        .map(|line| {
            line.trim_end_matches(|ch: char| {
                ch.is_whitespace() || matches!(ch, '\u{1c}'..='\u{1f}')
            })
        })
        .collect();
    hash(&selected.join("\n"))
}
fn header(source: &str, start: usize, end: usize) -> String {
    let selected = lines(source)
        .into_iter()
        .skip(start.saturating_sub(1))
        .take(end.min(start + 6).saturating_sub(start) + 1)
        .collect::<Vec<_>>()
        .join("\n");
    let mut header = selected.trim_start();
    while header.starts_with("#[") {
        let Some((_, rest)) = header.split_once(']') else {
            break;
        };
        header = rest.trim_start();
    }
    header.to_string()
}
fn private(language: Language, name: &str, source: &str, start: usize, end: usize) -> bool {
    let header = header(source, start, end);
    match language {
        Language::Python => crate::python::private(name),
        Language::TypeScript => crate::typescript::private(name, &header),
        Language::Clojure => crate::clojure::private(&header),
        Language::Java => crate::typescript::mentions_private(&header),
        Language::Go => name.chars().next().is_some_and(char::is_lowercase),
        Language::Lua => header
            .strip_prefix("local")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace)),
        _ => !header
            .strip_prefix("pub")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace)),
    }
}
pub fn mutation_id(
    file: &str,
    namespace: &str,
    form: &str,
    start: usize,
    end: usize,
    original: &str,
    mutant: &str,
) -> String {
    let json = serde_json::to_string(&serde_json::json!([
        file, namespace, form, start, end, original, mutant
    ]))
    .expect("serializing a mutation identity");
    let mut escaped = String::new();
    for ch in json.chars() {
        if ch < '\u{7f}' {
            escaped.push(ch);
        } else {
            let mut units = [0; 2];
            for unit in ch.encode_utf16(&mut units) {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}
fn mutation_field(id: &str, index: usize) -> Option<String> {
    let Value::Array(values) = serde_json::from_str::<Value>(id).ok()? else {
        return None;
    };
    values.get(index)?.as_str().map(str::to_owned)
}
pub fn mutation_file(id: &str) -> Option<String> {
    mutation_field(id, 0)
}
pub fn mutation_namespace(id: &str) -> Option<String> {
    mutation_field(id, 1)
}
fn replacement(
    language: Language,
    token: &str,
    parent: &str,
) -> Option<(&'static str, &'static str)> {
    if parent == "binary_expression" {
        return Some(match language {
            Language::Lua => match token {
                "+" => ("-", "arithmetic"),
                "-" => ("+", "arithmetic"),
                "*" => ("/", "arithmetic"),
                "/" => ("*", "arithmetic"),
                "//" => ("/", "arithmetic"),
                ">" => (">=", "comparison"),
                ">=" => (">", "comparison"),
                "<" => ("<=", "comparison"),
                "<=" => ("<", "comparison"),
                "==" => ("~=", "equality"),
                "~=" => ("==", "equality"),
                "and" => ("or", "logical"),
                "or" => ("and", "logical"),
                _ => return None,
            },
            _ => match token {
                "+" => ("-", "arithmetic"),
                "-" => ("+", "arithmetic"),
                "*" => ("/", "arithmetic"),
                "/" => ("*", "arithmetic"),
                "%" => ("*", "arithmetic"),
                ">" => (">=", "comparison"),
                ">=" => (">", "comparison"),
                "<" => ("<=", "comparison"),
                "<=" => ("<", "comparison"),
                "==" => ("!=", "equality"),
                "!=" => ("==", "equality"),
                "&&" => ("||", "logical"),
                "||" => ("&&", "logical"),
                "^" | "&" => ("|", "bitwise"),
                "|" => ("&", "bitwise"),
                "<<" => (">>", "bitwise"),
                ">>" => ("<<", "bitwise"),
                _ => return None,
            },
        });
    }
    if parent == "unary_expression" && matches!(token, "!" | "not" | "-") {
        return Some(("", "unary"));
    }
    None
}
fn leaf_site(
    language: Language,
    node: quality_core::grammar::Node,
    token: &str,
    parent: &str,
) -> Option<(String, &'static str)> {
    match language {
        Language::Python => crate::python::site(node, token),
        Language::TypeScript => crate::typescript::site(node, token),
        Language::Java => crate::operators::leaf(node, token, crate::operators::binary),
        Language::Go => crate::operators::leaf(node, token, |token| {
            (token != "/")
                .then(|| crate::operators::binary(token))
                .flatten()
        }),
        _ => replacement(language, token, parent)
            .or_else(|| match (node.kind(), token) {
                ("true", "true") => Some(("false", "boolean")),
                ("false", "false") => Some(("true", "boolean")),
                ("integer_literal" | "number", "0") => Some(("1", "constant")),
                ("integer_literal" | "number", "1") => Some(("0", "constant")),
                _ => None,
            })
            .map(|(mutant, category)| (mutant.to_string(), category)),
    }
}
type FormParts = (usize, Vec<(usize, usize, String)>);

pub type RawSite = (usize, usize, usize, String, String, &'static str);

pub fn raw_sites(language: Language, source: &str, path: &Path) -> Vec<RawSite> {
    let grammar = match language {
        Language::Clojure => return crate::clojure::raw_sites(source),
        Language::Rust => Grammar::Rust,
        Language::Lua => Grammar::Lua,
        Language::Python => Grammar::Python,
        Language::TypeScript => crate::typescript::grammar(path),
        Language::Go => Grammar::Go,
        Language::Java => Grammar::Java,
    };
    let tree = grammar.parse(source);
    let root = tree.root_node();
    let mut found = Vec::new();
    let mut cursor = root.walk();
    loop {
        if cursor.goto_first_child() {
            continue;
        }
        let node = cursor.node();
        if node.child_count() == 0 {
            let token = text(source, node);
            let parent = node.parent().map_or("", |node| node.kind());
            if let Some((mutant, category)) = leaf_site(language, node, token, parent) {
                found.push((
                    node.start_position().row + 1,
                    node.start_byte(),
                    node.end_byte(),
                    token.to_string(),
                    mutant,
                    category,
                ));
            }
        }
        loop {
            if cursor.node() == root {
                found.sort_by_key(|site| (site.0, site.1, site.2));
                return found;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                found.sort_by_key(|site| (site.0, site.1, site.2));
                return found;
            }
        }
    }
}

pub fn discover(
    source: &str,
    path: &Path,
    root: &Path,
    file_key: &str,
) -> std::io::Result<(Vec<Site>, Vec<Form>)> {
    let Some(language) = language_of(path) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let located = if path.is_absolute() {
        resolve(path)
    } else {
        resolve(&root.join(path))
    };
    let functions = functions_in_file(language, source, &posix(&located), &resolve(root))?;
    let mut forms: Vec<Form> = Vec::new();
    let mut grouped: BTreeMap<(String, String), FormParts> = BTreeMap::new();
    let mut owners = Vec::new();
    for function in &functions {
        let private = private(
            language,
            &function.name,
            source,
            function.start_line,
            function.end_line,
        );
        let id = format!(
            "{}/{}",
            if private { "defn-" } else { "defn" },
            function.name
        );
        let key = (function.namespace.clone(), id.clone());
        let position = if let Some((position, parts)) = grouped.get_mut(&key) {
            let form = &mut forms[*position];
            form.line = form.line.min(function.start_line);
            form.end_line = form.end_line.max(function.end_line);
            parts.push((
                function.start_line,
                function.end_line,
                digest(source, function.start_line, function.end_line),
            ));
            *position
        } else {
            let position = forms.len();
            forms.push(Form {
                id,
                namespace: function.namespace.clone(),
                name: function.name.clone(),
                private,
                file: file_key.to_string(),
                line: function.start_line,
                end_line: function.end_line,
                ..Form::default()
            });
            grouped.insert(
                key,
                (
                    position,
                    vec![(
                        function.start_line,
                        function.end_line,
                        digest(source, function.start_line, function.end_line),
                    )],
                ),
            );
            position
        };
        owners.push((function, position));
    }
    for (position, mut parts) in grouped.into_values() {
        parts.sort_by_key(|(start, end, _)| (*start, *end));
        forms[position].digest = hash(
            &parts
                .into_iter()
                .map(|(_, _, hash)| hash)
                .collect::<String>(),
        );
    }
    let mut found = Vec::new();
    for (line, start, end, token, mutant, category) in raw_sites(language, source, path) {
        let Some((function, position)) = owners
            .iter()
            .filter(|(function, _)| function.start_line <= line && line <= function.end_line)
            .min_by_key(|(function, _)| {
                (function.end_line - function.start_line, function.start_line)
            })
        else {
            continue;
        };
        let form = &forms[*position];
        found.push(Site {
            file: file_key.to_string(),
            namespace: function.namespace.clone(),
            form_id: form.id.clone(),
            name: function.name.clone(),
            line,
            start,
            end,
            mutation_id: mutation_id(
                file_key,
                &function.namespace,
                &form.id,
                start,
                end,
                &token,
                &mutant,
            ),
            original: token,
            mutant,
            category: category.to_string(),
        });
    }
    found.sort_by_key(|site| (site.line, site.start, site.end));
    forms.sort_by_key(|form| form.line);
    Ok((found, forms))
}
pub fn apply_site(source: &str, site: &Site) -> String {
    format!(
        "{}{}{}",
        &source[..site.start],
        site.mutant,
        &source[site.end..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use quality_core::grammar::preorder;

    #[test]
    fn raw_sites_cursor_walk_matches_preorder_across_languages() {
        let cases = [
            (Language::Lua, Path::new("empty.lua"), ""),
            (
                Language::Lua,
                Path::new("calc.lua"),
                "local function f(x)\n  if x >= 1 and not false then\n    return x + 0\n  end\n  return x // 2\nend\n",
            ),
            (
                Language::Rust,
                Path::new("lib.rs"),
                "pub fn f(x: i32) -> bool { x + 1 >= 0 && !false }\n",
            ),
            (
                Language::Python,
                Path::new("calc.py"),
                "def f(x):\n    return x + 1 if x >= 0 and not False else 0\n",
            ),
            (
                Language::TypeScript,
                Path::new("calc.ts"),
                "export function f(x: number): boolean { return x + 1 >= 0 && !false; }\n",
            ),
        ];
        for (language, path, source) in cases {
            let grammar = match language {
                Language::Lua => Grammar::Lua,
                Language::Rust => Grammar::Rust,
                Language::Python => Grammar::Python,
                Language::TypeScript => crate::typescript::grammar(path),
                _ => unreachable!(),
            };
            let tree = grammar.parse(source);
            let mut expected = Vec::new();
            for node in preorder(tree.root_node()) {
                if node.child_count() != 0 {
                    continue;
                }
                let token = text(source, node);
                let parent = node.parent().map_or("", |node| node.kind());
                if let Some((mutant, category)) = leaf_site(language, node, token, parent) {
                    expected.push((
                        node.start_position().row + 1,
                        node.start_byte(),
                        node.end_byte(),
                        token.to_string(),
                        mutant,
                        category,
                    ));
                }
            }
            expected.sort_by_key(|site| (site.0, site.1, site.2));
            assert_eq!(
                raw_sites(language, source, path),
                expected,
                "{language:?} ({})",
                path.display()
            );
        }
    }
}
