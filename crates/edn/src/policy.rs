use crate::Value;
use crate::record::{
    drop_keys, flag, get, get_raw, local_name, name, num, put, record, seq, truthy,
};

pub const PROPOSAL_NOTICE: &str = "PROPOSAL — not instantiated in code";

fn truthy_or<'a>(v: Option<&'a Value>, d: &'a Value) -> &'a Value {
    match v {
        Some(x) if truthy(v) => x,
        _ => d,
    }
}

pub fn id(x: &Value) -> Value {
    Value::keyword(local_name(x).unwrap_or_default())
}

pub fn ids(xs: &[Value]) -> Vec<Value> {
    xs.iter().map(id).collect()
}

pub fn matches_prefix(x: &Value, p: &Value) -> bool {
    let (x, p) = (name(x), name(p));
    x == p || x.starts_with(&format!("{p}."))
}

pub fn omitted_id(x: &Value, omit: Option<&Value>) -> bool {
    seq(omit).iter().any(|p| matches_prefix(x, p))
}

pub fn kind_rank(k: Option<&Value>) -> i64 {
    match k.map(name).as_deref() {
        Some("implements" | "inheritance") => 4,
        Some("composition") => 3,
        Some("aggregation") => 2,
        Some("association") => 1,
        _ => 0,
    }
}

pub fn rank_of<'a>(x: &Value, ranks: &'a Value) -> Option<&'a Value> {
    let mut n = Some(name(x));
    while let Some(cur) = n {
        if let Some(v) = ranks.get(&Value::keyword(&cur))
            && truthy(Some(v))
        {
            return Some(v);
        }
        n = cur.rsplit_once('.').map(|(parent, _)| parent.to_owned());
    }
    None
}

pub fn violating_dependency(e: &Value, ranks: &Value) -> bool {
    if get(e, "kind") != Some(&Value::keyword("dependency")) {
        return false;
    }
    match (
        get(e, "from").and_then(|v| rank_of(v, ranks)).and_then(num),
        get(e, "to").and_then(|v| rank_of(v, ranks)).and_then(num),
    ) {
        (Some(f), Some(t)) => f < t,
        _ => false,
    }
}

pub fn mark_violations(edges: &[Value], ranks: &Value) -> Vec<Value> {
    edges
        .iter()
        .map(|e| {
            let mut c = drop_keys(e, &["violating"]);
            if violating_dependency(e, ranks) {
                put(&mut c, "violating", Value::Bool(true));
            }
            c
        })
        .collect()
}

pub fn with_levels(classes: &[Value], ranks: &Value, clear: bool) -> Vec<Value> {
    classes
        .iter()
        .map(|c| {
            let mut out = if clear {
                drop_keys(c, &["level"])
            } else {
                c.clone()
            };
            if !flag(c, "foreign")
                && let Some(rank) = get(c, "id").and_then(|cid| rank_of(cid, ranks))
            {
                put(&mut out, "level", rank.clone());
            }
            out
        })
        .collect()
}

pub fn apply_edge_kinds(edges: &[Value], kinds: Option<&Value>, omit: &[Value]) -> Vec<Value> {
    let empty = Value::Map(vec![]);
    let kinds = truthy_or(kinds, &empty);
    let mut out = Vec::new();
    for e in edges {
        let pair = vec![
            get(e, "from").cloned().unwrap_or(Value::Nil),
            get(e, "to").cloned().unwrap_or(Value::Nil),
        ];
        if omit.iter().any(|p| ids(seq(Some(p))) == pair) {
            continue;
        }
        let mut c = e.clone();
        if let Some(k) = kinds.get(&Value::Vector(pair))
            && truthy(Some(k))
        {
            put(&mut c, "kind", k.clone());
            if let Some(Value::Vector(deps)) = get(&c, "deps") {
                let deps = deps
                    .iter()
                    .map(|dep| {
                        let mut dep = dep.clone();
                        put(&mut dep, "kind", k.clone());
                        if k != &Value::keyword("dependency") {
                            dep = drop_keys(&dep, &["violating"]);
                        }
                        dep
                    })
                    .collect();
                put(&mut c, "deps", Value::Vector(deps));
            }
        }
        if get(&c, "kind") != Some(&Value::keyword("dependency")) {
            c = drop_keys(&c, &["violating"]);
        }
        out.push(c);
    }
    out
}

pub fn nse_ids(nses: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for x in seq(nses) {
        if matches!(x, Value::Map(_)) {
            out.extend(nse_ids(get(x, "nses")));
        } else {
            out.push(id(x));
        }
    }
    out
}

fn nse_entry(x: &Value) -> Value {
    if !matches!(x, Value::Map(_)) {
        return id(x);
    }
    let cid = id(truthy_or(
        get(x, "id").or_else(|| get(x, "label")),
        &Value::Nil,
    ));
    let nses: Vec<Value> = seq(get(x, "nses")).iter().map(nse_entry).collect();
    let mut out = x.clone();
    put(&mut out, "id", cid.clone());
    let label = Value::String(name(&cid));
    put(
        &mut out,
        "label",
        truthy_or(get(x, "label"), &label).clone(),
    );
    put(&mut out, "nses", Value::Vector(nses));
    out
}

fn layers_from(xs: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, x) in seq(xs).iter().enumerate() {
        if matches!(x, Value::Map(_)) {
            let fallback = Value::keyword(&format!("layer-{i}"));
            let cid = id(truthy_or(
                get(x, "id").or_else(|| get(x, "label")),
                &fallback,
            ));
            let nses: Vec<Value> = seq(get(x, "nses")).iter().map(nse_entry).collect();
            let mut out_x = x.clone();
            put(&mut out_x, "id", cid.clone());
            let label = Value::String(name(&cid));
            put(
                &mut out_x,
                "label",
                truthy_or(get(x, "label"), &label).clone(),
            );
            put(&mut out_x, "nses", Value::Vector(nses));
            out.push(out_x);
        }
    }
    out
}

pub fn normalize_proposal(p: Option<&Value>) -> Option<Value> {
    let p = p?;
    let layers = match p {
        Value::Vector(_) => layers_from(Some(p)),
        Value::Map(_) => layers_from(get(p, "layers")),
        _ => return None,
    };
    if layers.is_empty() {
        return None;
    }
    let notice = Value::String(PROPOSAL_NOTICE.into());
    let mut r = record(vec![
        (
            "notice",
            match p {
                Value::Map(_) => truthy_or(get(p, "notice"), &notice).clone(),
                _ => notice,
            },
        ),
        ("layers", Value::Vector(layers)),
    ]);
    if matches!(p, Value::Map(_)) {
        put(&mut r, "omit", Value::Vector(ids(seq(get(p, "omit")))));
    }
    Some(r)
}

fn named(p: &Value, i: usize) -> Option<Value> {
    if !matches!(p, Value::Map(_)) {
        return None;
    }
    let fallback = Value::keyword(&format!("proposal-{i}"));
    let cid = id(truthy_or(get(p, "id"), &fallback));
    let normalized = normalize_proposal(Some(p));
    let mut out = p.clone();
    put(&mut out, "id", cid.clone());
    let fallback_name = Value::String(name(&cid));
    let name_v = truthy_or(get(p, "name").or_else(|| get(p, "label")), &fallback_name);
    let name_s = match name_v {
        Value::String(s) => Value::String(s.clone()),
        other => Value::String(name(other)),
    };
    put(&mut out, "name", name_s);
    put(
        &mut out,
        "layers",
        normalized
            .as_ref()
            .and_then(|n| get(n, "layers").cloned())
            .unwrap_or(Value::Vector(vec![])),
    );
    put(&mut out, "omit", Value::Vector(ids(seq(get(p, "omit")))));
    let notice = Value::String(PROPOSAL_NOTICE.into());
    put(
        &mut out,
        "notice",
        truthy_or(get(p, "notice"), &notice).clone(),
    );
    Some(out)
}

pub fn named_proposals(x: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    match get(x, "proposals") {
        Some(Value::Vector(xs)) => {
            for (i, p) in xs.iter().enumerate() {
                if let Some(n) = named(p, i) {
                    out.push(n);
                }
            }
        }
        _ => {
            if let Some(one) = get(x, "proposal") {
                match one {
                    Value::Map(_) if flag(one, "name") || !seq(get(one, "layers")).is_empty() => {
                        if let Some(n) = named(one, 0) {
                            out.push(n);
                        }
                    }
                    Value::Vector(_) => {
                        if let Some(n) = normalize_proposal(Some(one)) {
                            out.push(record(vec![
                                ("id", Value::keyword("proposal")),
                                ("name", Value::String("Proposal".into())),
                                (
                                    "layers",
                                    get(&n, "layers").cloned().unwrap_or(Value::Vector(vec![])),
                                ),
                                ("notice", get(&n, "notice").cloned().unwrap_or(Value::Nil)),
                            ]));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

pub fn proposal_by_id(x: &Value, want: Option<&Value>) -> Option<Value> {
    let want = want?;
    if matches!(want, Value::Nil) {
        return None;
    }
    let want_id = id(want);
    named_proposals(x)
        .into_iter()
        .find(|p| get(p, "id") == Some(&want_id))
}

pub fn proposal_layers(x: &Value) -> Vec<Value> {
    if let Some(first) = named_proposals(x).into_iter().next() {
        return seq(get(&first, "layers")).to_vec();
    }
    let value = match x {
        Value::Map(_) if get_raw(x, "proposal").is_some() => {
            get(x, "proposal").cloned().unwrap_or(Value::Nil)
        }
        _ => x.clone(),
    };
    normalize_proposal(Some(&value))
        .map(|n| seq(get(&n, "layers")).to_vec())
        .unwrap_or_default()
}

pub fn ranks_from_layers(layers: &[Value]) -> Value {
    let mut r = Value::Map(vec![]);
    for (i, layer) in layers.iter().enumerate() {
        let items = if matches!(layer, Value::Map(_)) {
            nse_ids(get(layer, "nses"))
        } else {
            seq(Some(layer)).to_vec()
        };
        for x in items {
            r.assoc(x, Value::Integer(i as i64));
        }
    }
    r
}
