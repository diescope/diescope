use super::*;

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>$archiver</key>
	<string>NSKeyedArchiver</string>
	<key>$objects</key>
	<array>
		<string>$null</string>
		<dict>
			<key>CF$UID</key>
			<integer>3</integer>
		</dict>
		<real>0.5</real>
		<string>a &lt;b&gt; &amp; c</string>
		<true/>
		<false/>
		<array/>
		<dict/>
		<string></string>
		<integer>10102404371200570256</integer>
	</array>
	<key>$version</key>
	<integer>-100000</integer>
</dict>
</plist>
"#;

#[test]
fn a_plist_round_trips() {
    let v = parse(XML).unwrap();
    assert_eq!(
        v.get("$archiver"),
        Some(&Value::String("NSKeyedArchiver".into()))
    );
    let Some(Value::Array(objs)) = v.get("$objects") else {
        panic!("no $objects")
    };
    assert_eq!(objs.len(), 10);
    assert_eq!(objs[9], Value::Integer(10_102_404_371_200_570_256));
    assert_eq!(objs[2], Value::Real("0.5".into()));
    assert_eq!(objs[3], Value::String("a <b> & c".into()));
    assert_eq!(
        (&objs[4], &objs[5]),
        (&Value::Bool(true), &Value::Bool(false))
    );
    assert_eq!(v.get("$version"), Some(&Value::Integer(-100000)));
    // plutil's layout: the write reproduces the input exactly.
    assert_eq!(write(&v), XML);
}

fn wrap(inner: &str) -> String {
    format!("<plist version=\"1.0\">{inner}</plist>")
}

fn refusal(xml: &str) -> String {
    parse(xml).unwrap_err().to_string()
}

#[test]
fn what_this_doesnt_read_is_an_error() {
    assert_eq!(
        refusal(&wrap("<data>AAAA</data>")),
        "<data> isn't a plist value this reads"
    );
    assert_eq!(
        refusal(&wrap("<date>2026-10-07T00:00:00Z</date>")),
        "<date> isn't a plist value this reads"
    );
    assert_eq!(
        refusal(&wrap("<dict><string>x</string></dict>")),
        "a dict entry starts with <string>, not <key>"
    );
    assert_eq!(
        refusal(&wrap("<integer>x</integer>")),
        "a bad integer \"x\""
    );
    assert_eq!(
        refusal(&wrap("<true/><true/>")),
        "more than one value in the plist, or no </plist>"
    );
    assert_eq!(
        refusal(&wrap("<string>&#0;</string>")),
        "an unknown entity &#0;"
    );
    assert_eq!(
        refusal(&wrap("<string>&nbsp;</string>")),
        "an unknown entity &nbsp;"
    );
    let deep = format!("{}{}", "<array>".repeat(100), "</array>".repeat(100));
    assert_eq!(
        refusal(&wrap(&deep)),
        "the plist nests deeper than 64 levels"
    );
    let ok = format!("{}{}", "<array>".repeat(10), "</array>".repeat(10));
    assert!(parse(&wrap(&ok)).is_ok());
    // plutil writes an empty string as <string></string>; <string/> reads too.
    assert_eq!(
        parse(&wrap("<string/>")).unwrap(),
        Value::String(String::new())
    );
}

#[test]
fn malformed_input_is_refused_by_name() {
    assert_eq!(refusal("<dict/>"), "no <plist> element");
    assert_eq!(refusal("<plist version=\"1.0\""), "an unclosed <plist>");
    assert_eq!(refusal("<plist>text</plist>"), "expected a tag at byte 7");
    assert_eq!(refusal("<plist><dict"), "an unclosed tag");
    assert_eq!(refusal(&wrap("<string>x")), "no </string>");
    assert_eq!(refusal(&wrap("<dict><key>k</dict>")), "no </key>");
    assert_eq!(
        refusal(&wrap("<string>a &amp b</string>")),
        "an unterminated entity"
    );
    assert_eq!(
        refusal("<plist><dict><key>k</key><true/>"),
        "expected a tag at byte 32"
    );
    assert_eq!(
        refusal("<plist><array><true/>"),
        "expected a tag at byte 21"
    );
    assert_eq!(
        refusal("<plist><true/>"),
        "more than one value in the plist, or no </plist>"
    );
}

#[test]
fn numeric_entities_and_empty_keys_read() {
    assert_eq!(
        parse(&wrap("<string>&#x41;&#X42;&#67;</string>")).unwrap(),
        Value::String("ABC".into())
    );
    assert_eq!(
        parse(&wrap("<dict><key/><true/></dict>")).unwrap(),
        Value::Dict(vec![(String::new(), Value::Bool(true))])
    );
    assert_eq!(
        refusal(&wrap("<string>&#xZZ;</string>")),
        "an unknown entity &#xZZ;"
    );
    assert_eq!(
        refusal(&wrap("<integer/>")),
        "<integer> isn't a plist value this reads"
    );
}
