use edn::Value;
use edn::record::{
    flag, get, get_raw, is_true, local_name, num, num_or, put, record, remove, seq, text, truthy,
};

fn read(text: &str) -> Value {
    edn::parse(text).unwrap()
}

#[test]
fn record_accessors_truthiness_and_mutations() {
    let m = read(
        r#"{:id :a :gone nil "id" 1 :t true :f false :zero 0 :empty "" :xs [1 2] :i 68 :fl 68.0 :half 0.5}"#,
    );
    assert_eq!(Some(&Value::keyword("a")), get(&m, "id"));
    assert_eq!(None, get(&m, "gone"));
    assert_eq!(Some(&Value::Nil), get_raw(&m, "gone"));
    assert_eq!(None, get_raw(&m, "missing"));

    for f in ["missing", "gone", "f"] {
        assert!(!flag(&m, f) && !truthy(m.get(&Value::keyword(f))));
    }
    for t in ["t", "zero", "empty", "xs", "id"] {
        assert!(flag(&m, t) && truthy(get(&m, t)));
    }
    assert!(is_true(&m, "t") && !is_true(&m, "f") && !is_true(&m, "zero"));

    assert_eq!(Some(68.0), get(&m, "i").and_then(num));
    assert_eq!(Some(68.0), get(&m, "fl").and_then(num));
    assert_eq!(
        (0.5, 9.0),
        (
            num_or(get(&m, "half"), 9.0),
            num_or(get(&m, "missing"), 9.0)
        )
    );
    assert_eq!(&[Value::Integer(1), Value::Integer(2)], seq(get(&m, "xs")));
    assert!(seq(get(&m, "id")).is_empty());

    assert_eq!(
        Some("engine.parser"),
        local_name(&Value::keyword("uml/engine.parser"))
    );
    assert_eq!(
        Some("uml/engine.parser"),
        text(&Value::keyword("uml/engine.parser"))
    );
    assert_eq!(None, text(&Value::Bool(true)));

    let mut r = record(vec![("session", Value::String("a".into()))]);
    put(&mut r, "session", Value::String("b".into()));
    put(&mut r, "gone", Value::Nil);
    assert_eq!(r#"{:gone nil :session "b"}"#, edn::encode(&r).unwrap());
    remove(&mut r, "gone");
    assert_eq!(r#"{:session "b"}"#, edn::encode(&r).unwrap());
}
