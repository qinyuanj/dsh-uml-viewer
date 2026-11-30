use quality_core::grammar::{Node, children, text};
use quality_core::language::Language;
use quality_core::snapshot::string;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Normalized {
    Keyword(String),
    Name(String),
    Vector(Vec<Normalized>),
}

impl Normalized {
    #[cfg(test)]
    pub(crate) fn printed(&self) -> String {
        match self {
            Self::Keyword(s) => format!(":{s}"),
            Self::Name(s) => string(s),
            Self::Vector(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Normalized::printed)
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        }
    }

    pub(crate) fn collect(&self, found: &mut HashSet<String>) -> usize {
        let mut buf = String::new();
        self.write_and_collect(&mut buf, found)
    }

    fn write_and_collect(&self, buf: &mut String, found: &mut HashSet<String>) -> usize {
        let start = buf.len();
        let count = match self {
            Self::Keyword(s) => {
                buf.push(':');
                buf.push_str(s);
                1
            }
            Self::Name(s) => {
                buf.push_str(&string(s));
                1
            }
            Self::Vector(items) => {
                buf.push('[');
                let mut total = 1;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        buf.push(' ');
                    }
                    total += item.write_and_collect(buf, found);
                }
                buf.push(']');
                total
            }
        };
        let printed = &buf[start..];
        if !found.contains(printed) {
            found.insert(printed.to_owned());
        }
        count
    }
}

fn keyword(name: &str) -> Normalized {
    Normalized::Keyword(name.to_string())
}
fn symbol(source: &str, node: Node) -> Normalized {
    Normalized::Vector(vec![
        keyword("symbol"),
        Normalized::Name(text(source, node).to_string()),
    ])
}
fn identifier(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "package_identifier"
    )
}
fn attribute(kind: &str) -> bool {
    matches!(
        kind,
        "attribute"
            | "member_expression"
            | "selector_expression"
            | "field_access"
            | "field_expression"
            | "dot_index_expression"
            | "method_index_expression"
    )
}
fn path(kind: &str) -> bool {
    matches!(
        kind,
        "scoped_identifier" | "scoped_type_identifier" | "generic_type"
    )
}
fn type_args(kind: &str) -> bool {
    matches!(kind, "type_arguments" | "type_parameters")
}
/// Lua's `~=`, `//`, `..` and `#` are operators only in Lua
/// (`_LANGUAGE_OPERATORS`); Rust and Python spell other tokens the same way.
fn operator(kind: &str, language: Option<Language>) -> bool {
    if language == Some(Language::Lua) && matches!(kind, "~=" | "//" | ".." | "#") {
        return true;
    }
    matches!(
        kind,
        "+" | "-"
            | "*"
            | "/"
            | "%"
            | "**"
            | "=="
            | "!="
            | "<"
            | ">"
            | "<="
            | ">="
            | "==="
            | "!=="
            | "&&"
            | "||"
            | "&"
            | "|"
            | "^"
            | "<<"
            | ">>"
            | ">>>"
            | "+="
            | "-="
            | "*="
            | "/="
            | "%="
            | "&="
            | "|="
            | "^="
            | "<<="
            | ">>="
            | ">>>="
            | "!"
            | "~"
            | "++"
            | "--"
            | "and"
            | "or"
            | "not"
            | "??"
            | "?."
            | "="
            | ":="
            | "=>"
            | "?"
    )
}
fn literal(node: Node) -> bool {
    let kind = node.kind();
    matches!(
        kind,
        "string"
            | "string_literal"
            | "interpreted_string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "rune_literal"
            | "character_literal"
            | "number"
            | "integer"
            | "float"
            | "decimal_integer_literal"
            | "hex_integer_literal"
            | "octal_integer_literal"
            | "binary_integer_literal"
            | "decimal_floating_point_literal"
            | "hex_floating_point_literal"
            | "int_literal"
            | "float_literal"
            | "imaginary_literal"
            | "integer_literal"
            | "true"
            | "false"
            | "null"
            | "nil"
            | "none"
            | "undefined"
            | "null_literal"
            | "boolean_literal"
            | "template_string"
            | "regex"
            | "regex_literal"
    ) && !(kind == "string" && children(node).iter().any(|n| n.kind() == "interpolation"))
}
fn named(node: Node) -> Vec<Node> {
    children(node).into_iter().filter(Node::is_named).collect()
}
fn extend<'a>(
    out: &mut Vec<Normalized>,
    nodes: impl IntoIterator<Item = Node<'a>>,
    source: &str,
    language: Option<Language>,
) {
    out.extend(
        nodes
            .into_iter()
            .filter_map(|n| normalize(n, source, false, language)),
    );
}

fn normalize(
    node: Node,
    source: &str,
    head: bool,
    language: Option<Language>,
) -> Option<Normalized> {
    let kind = node.kind();
    if matches!(
        kind,
        "comment" | "line_comment" | "block_comment" | "documentation_comment" | "doc_comment"
    ) {
        return None;
    }
    if operator(kind, language) {
        return Some(Normalized::Vector(vec![
            keyword("symbol"),
            Normalized::Name(kind.to_string()),
        ]));
    }
    if !node.is_named() {
        return None;
    }
    if identifier(kind) {
        return Some(if head {
            symbol(source, node)
        } else {
            keyword("symbol")
        });
    }
    if literal(node) {
        return Some(keyword("literal"));
    }
    let kids = named(node);
    if kind == "parenthesized_expression" && kids.len() == 1 {
        return normalize(kids[0], source, head, language);
    }
    if matches!(
        kind,
        "call"
            | "function_call"
            | "call_expression"
            | "method_invocation"
            | "object_creation_expression"
            | "new_expression"
    ) {
        let mut out = vec![keyword(kind)];
        let split = kids
            .iter()
            .position(|n| matches!(n.kind(), "argument_list" | "arguments"))
            .unwrap_or(kids.len());
        let incoming = &kids[..split];
        let rest: Vec<_> = incoming
            .iter()
            .copied()
            .filter(|n| !type_args(n.kind()))
            .collect();
        if let Some((callee, receivers)) = rest.split_last() {
            extend(&mut out, receivers.iter().copied(), source, language);
            out.push(normalize_callee(*callee, source, language));
        }
        extend(
            &mut out,
            incoming.iter().copied().filter(|n| type_args(n.kind())),
            source,
            language,
        );
        if let Some(args) = kids.get(split) {
            extend(&mut out, [*args], source, language);
        }
        return Some(Normalized::Vector(out));
    }
    if attribute(kind) {
        return Some(normalize_attribute(node, source, head, language));
    }
    let mut out = vec![keyword(kind)];
    extend(&mut out, children(node), source, language);
    Some(Normalized::Vector(out))
}

fn normalize_callee(node: Node, source: &str, language: Option<Language>) -> Normalized {
    if identifier(node.kind()) {
        return symbol(source, node);
    }
    if attribute(node.kind()) {
        return normalize_attribute(node, source, true, language);
    }
    if path(node.kind()) {
        let mut out = vec![keyword(node.kind())];
        for child in named(node) {
            if identifier(child.kind()) {
                out.push(symbol(source, child));
            } else if path(child.kind()) {
                out.push(normalize_callee(child, source, language));
            } else {
                extend(&mut out, [child], source, language);
            }
        }
        return Normalized::Vector(out);
    }
    normalize(node, source, true, language).unwrap_or_else(|| keyword("symbol"))
}
fn normalize_attribute(
    node: Node,
    source: &str,
    head: bool,
    language: Option<Language>,
) -> Normalized {
    let mut out = vec![keyword(node.kind())];
    if let Some((name, objects)) = named(node).split_last() {
        extend(&mut out, objects.iter().copied(), source, language);
        if head {
            out.push(normalize_callee(*name, source, language));
        } else {
            extend(&mut out, [*name], source, language);
        }
    }
    Normalized::Vector(out)
}

#[cfg(test)]
pub(crate) fn normalized(
    node: Node,
    source: &str,
    language: Option<Language>,
) -> Option<Normalized> {
    normalize(node, source, false, language)
}

pub(crate) fn normalized_shape(
    node: Node,
    source: &str,
    language: Option<Language>,
) -> Option<(usize, HashSet<String>)> {
    let form = normalize(node, source, false, language)?;
    let mut found = HashSet::new();
    let count = form.collect(&mut found);
    Some((count, found))
}
