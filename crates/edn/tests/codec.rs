use edn::{Value, encode, parse};

fn round(text: &str) -> String {
    encode(&parse(text).unwrap()).unwrap()
}

#[test]
fn codec_round_trips_scalars_unicode_collections_tags_and_comments() {
    assert_eq!(
        Value::String("é中😀 A".into()),
        parse(r#""\u00e9\u4E2d\ud83d\ude00 \u0041""#).unwrap()
    );
    assert_eq!(
        r#""a\u0001\n\t\"\\\u001f中""#,
        encode(&Value::String("a\u{1}\n\t\"\\\u{1f}中".into())).unwrap()
    );
    assert_eq!(
        "{:a 1 :b {:x nil :y true} :c [2 3]}",
        round("{:c [2 3] :b {:y true :x nil} :a 1}")
    );
    assert_eq!(round("{:b 1 :a 2}"), round("{:a 2, :b 1}"));
    assert_eq!("#{\"c\" :a :b}", round("#{\"c\" :b :a}"));
    assert_eq!(r#"#my.ns/tag {:a 1}"#, round("#my.ns/tag {:a 1}"));
    assert_eq!(
        "{:a 1 :b [1 3]}",
        round(";; h\n{:a 1 ; t\n #_ :gone #_ {:n [1]} :b [1 #_ 2 3] #_ :end}")
    );
    assert_eq!(
        "[nil true false :ns/key uml.domain -> + -1 0 42]",
        round("[nil true false :ns/key uml.domain -> + -1 +0 42]")
    );
    assert_eq!("[68.0 100 1e-6 0.5 1.0]", round("[68.0 100 1.0E-6 0.5 1.]"));
    assert_eq!(parse("68").unwrap(), parse("68.0").unwrap());
    assert_eq!(
        Value::Integer(-9_007_199_254_740_991),
        parse("-9007199254740991").unwrap()
    );

    let mut value = parse("{[:a 1] :vector-key :x 1}").unwrap();
    assert_eq!(
        Some(&Value::keyword("vector-key")),
        value.get(&parse("[:a 1]").unwrap())
    );
    value.assoc(Value::keyword("x"), Value::Integer(2));
    value.assoc(Value::keyword("y"), Value::Nil);
    assert_eq!("{:x 2 :y nil [:a 1] :vector-key}", encode(&value).unwrap());
}

#[test]
fn codec_rejects_invalid_unicode_numbers_structures_and_non_finite_floats() {
    for bad in [
        r#""\u12""#,
        r#""\uZZZZ""#,
        r#""\ud83d""#,
        r#""\ude00""#,
        "#{:a :a}",
        "1/2",
        "1N",
        "1.5M",
        "0x10",
        "1e",
        "1.2.3",
        "1e400",
        "9007199254740992",
        "1e16",
        "{:a 1 :a 2}",
        "{:a}",
        "[1 2",
        "\"abc",
        "1 2",
        "(1 2)",
    ] {
        let err = parse(bad).unwrap_err();
        assert!(err.offset >= 1, "{bad}: {err}");
    }
    assert!(encode(&Value::Float(f64::NAN)).is_err());
    assert!(encode(&Value::Float(f64::INFINITY)).is_err());
}
