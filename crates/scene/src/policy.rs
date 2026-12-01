use edn::Value;
use edn::record::{drop_keys, get, is_true, put, record, seq};

pub use edn::policy::{
    PROPOSAL_NOTICE, kind_rank, named_proposals, normalize_proposal, nse_ids, omitted_id,
    proposal_by_id, ranks_from_layers,
};

pub(crate) fn leaf_dependency(e: &Value) -> Value {
    record(vec![
        (
            "from",
            get(e, "orig-from")
                .or_else(|| get(e, "from"))
                .cloned()
                .unwrap_or(Value::Nil),
        ),
        (
            "to",
            get(e, "orig-to")
                .or_else(|| get(e, "to"))
                .cloned()
                .unwrap_or(Value::Nil),
        ),
        ("kind", get(e, "kind").cloned().unwrap_or(Value::Nil)),
        ("violating", Value::Bool(is_true(e, "violating"))),
    ])
}

pub fn merge_edges(edges: &[Value]) -> Value {
    struct Group {
        pair: (Value, Value),
        violating: bool,
        best: Value,
        deps: Vec<Value>,
    }
    let mut groups: Vec<Group> = Vec::new();
    for e in edges {
        let pair = (
            get(e, "from").cloned().unwrap_or(Value::Nil),
            get(e, "to").cloned().unwrap_or(Value::Nil),
        );
        let gi = groups
            .iter()
            .position(|g| g.pair == pair)
            .unwrap_or_else(|| {
                groups.push(Group {
                    pair,
                    violating: false,
                    best: e.clone(),
                    deps: Vec::new(),
                });
                groups.len() - 1
            });
        let group = &mut groups[gi];
        group.deps.push(leaf_dependency(e));
        group.violating = group.violating || is_true(e, "violating");
        if kind_rank(get(e, "kind")) >= kind_rank(get(&group.best, "kind")) {
            group.best = e.clone();
        }
    }
    let best: Vec<Value> = groups
        .iter()
        .map(|group| {
            let mut b = drop_keys(&group.best, &["violating"]);
            put(&mut b, "deps", Value::Vector(group.deps.clone()));
            if get(&b, "kind") == Some(&Value::keyword("dependency")) && group.violating {
                put(&mut b, "violating", Value::Bool(true));
            }
            b
        })
        .collect();
    let keys: Vec<(&str, &str)> = groups
        .iter()
        .map(|g| match (&g.pair.0, &g.pair.1) {
            (Value::Keyword(a), Value::Keyword(b)) => (a.as_str(), b.as_str()),
            _ => panic!("pair order only hashes keyword pairs"),
        })
        .collect();
    Value::Vector(
        edn::pair_order::indices(&keys)
            .into_iter()
            .map(|i| best[i].clone())
            .collect(),
    )
}

pub fn restamp_ranks(classes: &[Value], edges: &[Value], ranks: &Value) -> Value {
    record(vec![
        (
            "classes",
            Value::Vector(edn::policy::with_levels(classes, ranks, true)),
        ),
        (
            "edges",
            Value::Vector(edn::policy::mark_violations(edges, ranks)),
        ),
    ])
}

pub fn apply_edge_kinds(edges: &[Value], kinds: Option<&Value>, omit: Option<&Value>) -> Value {
    Value::Vector(edn::policy::apply_edge_kinds(edges, kinds, seq(omit)))
}
