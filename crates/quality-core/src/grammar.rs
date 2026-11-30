use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

pub use tree_sitter::Node;
use tree_sitter::{Parser, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grammar {
    Python,
    TypeScript,
    Tsx,
    Lua,
    Rust,
    Go,
    Java,
}

impl Grammar {
    pub fn language(self) -> tree_sitter::Language {
        match self {
            Grammar::Python => tree_sitter_python::LANGUAGE.into(),
            Grammar::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Grammar::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Grammar::Lua => tree_sitter_lua::LANGUAGE.into(),
            Grammar::Rust => tree_sitter_rust::LANGUAGE.into(),
            Grammar::Go => tree_sitter_go::LANGUAGE.into(),
            Grammar::Java => tree_sitter_java::LANGUAGE.into(),
        }
    }

    pub fn parse(self, source: &str) -> Tree {
        thread_local! {
            static PARSERS: RefCell<HashMap<Grammar, Parser>> = RefCell::new(HashMap::new());
        }
        PARSERS.with(|parsers| {
            let mut parsers = parsers.borrow_mut();
            let parser = parsers.entry(self).or_insert_with(|| {
                let mut parser = Parser::new();
                parser
                    .set_language(&self.language())
                    .expect("a pinned grammar matches the tree-sitter ABI");
                parser
            });
            parser
                .parse(source, None)
                .expect("parsing without a timeout")
        })
    }
}

pub fn read_source(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(universal_newlines(&String::from_utf8_lossy(&bytes)))
}

pub fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn text<'a>(source: &'a str, node: Node) -> &'a str {
    &source[node.start_byte()..node.end_byte()]
}

pub fn start_line(node: Node) -> usize {
    node.start_position().row + 1
}

pub fn end_line(node: Node) -> usize {
    let end = node.end_position();
    if end.column == 0 {
        start_line(node).max(end.row)
    } else {
        end.row + 1
    }
}

pub fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

pub fn child_of_kind<'t>(node: Node<'t>, kinds: &[&str]) -> Option<Node<'t>> {
    children(node)
        .into_iter()
        .find(|child| kinds.contains(&child.kind()))
}

pub fn preorder(node: Node) -> Vec<Node> {
    let mut found = Vec::new();
    let mut cursor = node.walk();
    loop {
        found.push(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == node {
                return found;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return found;
            }
        }
    }
}

pub fn first_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    preorder(node).into_iter().find(|item| item.kind() == kind)
}

pub fn complexity(node: Node, is_decision: &dyn Fn(Node) -> bool) -> u32 {
    1 + preorder(node)
        .into_iter()
        .filter(|item| is_decision(*item))
        .count() as u32
}

pub fn binary_logic(node: Node, operators: &[&str]) -> bool {
    node.kind() == "binary_expression"
        && children(node)
            .iter()
            .any(|child| operators.contains(&child.kind()))
}
