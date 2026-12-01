use super::Function;
use crate::grammar::{Grammar, end_line, start_line, text};
use crate::language::Language;
use std::path::Path;
use tree_sitter::Node;

fn relative(path: &str, project_root: &str) -> String {
    let root = project_root.replace('\\', "/");
    let root = root.trim_end_matches('/');
    let mut relative = path.replace('\\', "/");
    if !root.is_empty()
        && root != "."
        && let Some(rest) = relative.strip_prefix(&format!("{root}/"))
    {
        relative = rest.to_string();
    }
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest.to_string();
    }
    relative
}

fn namespace(path: &str, project_root: &str) -> String {
    let mut path = relative(path, project_root);
    for root in ["src/lua/", "src/", "lua/"] {
        if let Some(rest) = path.strip_prefix(root) {
            path = rest.to_string();
            break;
        }
    }
    let mut path = path.as_str();
    if let Some(rest) = path.strip_suffix(".lua") {
        path = rest;
    }
    if let Some(rest) = path.strip_suffix("/init") {
        path = rest;
    }
    path.replace('/', ".")
}

fn binary_logic(node: Node) -> bool {
    if node.kind() != "binary_expression" {
        return false;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            if matches!(cursor.node().kind(), "and" | "or") {
                return true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

fn first_child_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.kind() == kind {
                return Some(child);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

fn function_header<'a, 't>(source: &'a str, node: Node<'t>) -> Option<(&'a str, Node<'t>)> {
    if node.kind() == "function_declaration" {
        let name = node.child_by_field_name("name")?;
        return Some((text(source, name), node));
    }
    let values = node.parent()?;
    let statement = values.parent()?;
    if values.kind() != "expression_list" || statement.kind() != "assignment_statement" {
        return None;
    }
    let targets = first_child_of_kind(statement, "variable_list")?;
    let mut values_cursor = values.walk();
    let index = values
        .named_children(&mut values_cursor)
        .position(|candidate| candidate == node)?;
    let mut targets_cursor = targets.walk();
    let target = targets.named_children(&mut targets_cursor).nth(index)?;
    let declaration = statement
        .parent()
        .filter(|n| n.kind() == "variable_declaration");
    Some((text(source, target), declaration.unwrap_or(statement)))
}

fn subtree_complexity(root: Node) -> u32 {
    let mut decisions = 0_u32;
    let mut cursor = root.walk();
    loop {
        let current = cursor.node();
        if matches!(
            current.kind(),
            "if_statement"
                | "elseif_statement"
                | "while_statement"
                | "repeat_statement"
                | "for_statement"
        ) || binary_logic(current)
        {
            decisions += 1;
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == root {
                return 1 + decisions;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return 1 + decisions;
            }
        }
    }
}

pub(super) fn functions(source: &str, path: &str, root: &Path) -> std::io::Result<Vec<Function>> {
    let tree = Grammar::Lua.parse(source);
    let root_node = tree.root_node();
    if root_node.has_error() {
        return Err(std::io::Error::other(format!(
            "Lua source does not parse: {path}"
        )));
    }
    let ns = namespace(path, &root.to_string_lossy());
    let mut result = Vec::new();
    let mut cursor = root_node.walk();
    loop {
        let node = cursor.node();
        if matches!(node.kind(), "function_declaration" | "function_definition") {
            if let Some((name, header)) = function_header(source, node) {
                result.push(Function::new(
                    name.to_string(),
                    ns.clone(),
                    subtree_complexity(node),
                    start_line(header),
                    end_line(node),
                    path.to_string(),
                    Language::Lua,
                ));
            }
        } else if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == root_node {
                return Ok(result);
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return Ok(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::functions;
    use std::path::Path;

    #[test]
    fn extracts_top_level_functions_line_ranges_and_complexity() {
        let source = "\
local M = {}

function M.branchy(a, b)
    if a and b then
        return 1
    elseif a or b then
        for i = 1, 3 do
            while i < 2 do
                i = i + 1
            end
        end
        repeat
            a = false
        until not a
        local function nested(x)
            if x == 1 then return 2 end
        end
        return nested(1)
    end
    return 0
end

local alpha, beta = function(x)
    return x + 1
end, function(y)
    return y and true or false
end

register(function()
    local function ignored_inside_callback()
        if true then return 1 end
    end
    return ignored_inside_callback()
end)

function M:method()
    return self
end
";
        let found = functions(source, "src/lua/pkg/init.lua", Path::new(".")).unwrap();
        let summary: Vec<(&str, &str, u32, usize, usize)> = found
            .iter()
            .map(|f| {
                (
                    f.name.as_str(),
                    f.namespace.as_str(),
                    f.complexity,
                    f.start_line,
                    f.end_line,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                // 1 + if + and + elseif + or + for + while + repeat + nested if = 9
                ("M.branchy", "pkg", 9, 3, 21),
                ("alpha", "pkg", 1, 23, 25),
                // 1 + and + or = 3
                ("beta", "pkg", 3, 23, 27),
                ("M:method", "pkg", 1, 36, 38),
            ]
        );
    }

    #[test]
    fn rejects_invalid_lua_syntax() {
        let err = functions("function broken(", "src/bad.lua", Path::new(".")).unwrap_err();
        assert_eq!(err.to_string(), "Lua source does not parse: src/bad.lua");
    }
}
