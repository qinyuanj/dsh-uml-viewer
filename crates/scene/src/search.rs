//! Class search (port of the deleted inspector's search,
//! `application/inspector.lua`): UTF-8 substring over class names and
//! namespaces, ASCII case-insensitive.

use edn::Value;
use edn::record::{flag, get, name, seq};

/// One search result row.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: Value,
    pub name: String,
    pub ns: String,
    pub label: String,
}

fn ascii_lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn proposal_omit<'a>(doc: &'a Value, extra: &Value) -> Option<&'a Value> {
    let pid = get(extra, "proposal-id").filter(|v| !matches!(v, Value::Nil))?;
    seq(get(doc, "proposals"))
        .iter()
        .find(|p| get(p, "id") == Some(pid))
        .and_then(|p| get(p, "omit"))
}

/// Search the loaded document's classes; results sort by namespace then id.
pub fn search(doc: &Value, query: &str) -> Vec<Match> {
    search_in(doc, &Value::Nil, query)
}

/// Search classes visible in the active view (`extra`), excluding `:foreign`
/// ellipses and classes hidden via policy or active proposal `:omit`.
pub fn search_in(doc: &Value, extra: &Value, query: &str) -> Vec<Match> {
    let query = ascii_lower(query.trim());
    if query.is_empty() {
        return vec![];
    }
    let doc_omit = get(doc, "omit");
    let prop_omit = proposal_omit(doc, extra);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut add = |c: &Value| {
        if flag(c, "foreign") {
            return;
        }
        let Some(id) = get(c, "id") else { return };
        if crate::policy::omitted_id(id, doc_omit) || crate::policy::omitted_id(id, prop_omit) {
            return;
        }
        let Ok(encoded_id) = edn::encode(id) else {
            return;
        };
        let class_name = match get(c, "name") {
            Some(Value::String(s)) => s.clone(),
            _ => name(id),
        };
        let ns = match get(c, "ns") {
            Some(Value::String(s)) => s.clone(),
            _ => name(id),
        };
        if (ascii_lower(&class_name).contains(&query) || ascii_lower(&ns).contains(&query))
            && seen.insert(encoded_id)
        {
            out.push(Match {
                id: id.clone(),
                label: format!("{class_name}  ·  {ns}"),
                name: class_name,
                ns,
            });
        }
    };
    for c in seq(get(doc, "classes")) {
        add(c);
    }
    for p in seq(get(doc, "packages")) {
        for c in seq(get(p, "classes")) {
            add(c);
        }
    }
    for d in seq(get(doc, "diagrams")) {
        for p in seq(get(d, "packages")) {
            for c in seq(get(p, "classes")) {
                add(c);
            }
        }
    }
    out.sort_by(|a, b| {
        if a.ns != b.ns {
            a.ns.cmp(&b.ns)
        } else {
            edn::encode(&a.id)
                .unwrap()
                .cmp(&edn::encode(&b.id).unwrap())
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_utf8_and_filters_foreign_omitted_and_packaged_diagrams() {
        let doc = edn::parse(
            "{:omit [:core.hidden]
              :proposals [{:id :p1 :name \"P1\" :layers [] :omit [:core.prop_hidden]}]
              :classes [{:id :core.order :name \"订单Order\" :ns \"uml.core.order\"}
                        {:id :core.hidden :name \"HiddenOrder\" :ns \"uml.core.hidden\"}
                        {:id :core.prop_hidden :name \"PropOrder\" :ns \"uml.core.prop_hidden\"}
                        {:id :libc :name \"libc\" :foreign true}]
              :diagrams [{:packages [{:id :pkg :classes [{:id :pkg.item :name \"订单Item\" :ns \"uml.pkg.item\"}]}]}]}",
        )
        .unwrap();

        let utf8_hits = search(&doc, "订单");
        assert_eq!(utf8_hits.len(), 2);
        assert_eq!(utf8_hits[0].name, "订单Order");
        assert_eq!(utf8_hits[1].name, "订单Item");

        assert!(search(&doc, "libc").is_empty());
        assert!(search(&doc, "HiddenOrder").is_empty());
        assert_eq!(search(&doc, "PropOrder").len(), 1);

        let prop_extra = edn::parse("{:proposal true :proposal-id :p1}").unwrap();
        assert!(search_in(&doc, &prop_extra, "PropOrder").is_empty());
    }
}
