use super::super::plist;
use super::super::xctrace_parse::{counters, Kind};
use super::*;

/// The shape of Xcode's stock template, cut to what `set_profile` touches, laid out as
/// plutil writes it: one settings dictionary whose keys and values are UIDs into
/// $objects, with the profile 0 and the shader profiler on, and `hangsThreshold` sharing
/// the 0.
const TEMPLATE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>$objects</key>
	<array>
		<string>$null</string>
		<string>counterscounterprofile</string>
		<string>countersshaderprofiler</string>
		<string>hangsThreshold</string>
		<integer>0</integer>
		<true/>
		<dict>
			<key>NS.keys</key>
			<array>
				<dict>
					<key>CF$UID</key>
					<integer>3</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>1</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>2</integer>
				</dict>
			</array>
			<key>NS.objects</key>
			<array>
				<dict>
					<key>CF$UID</key>
					<integer>4</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>4</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>5</integer>
				</dict>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#;

/// `TEMPLATE` after `set_profile(.., 4)`: the 4 and the false appended, and the two
/// settings repointed at them.
const PROFILE_4: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>$objects</key>
	<array>
		<string>$null</string>
		<string>counterscounterprofile</string>
		<string>countersshaderprofiler</string>
		<string>hangsThreshold</string>
		<integer>0</integer>
		<true/>
		<dict>
			<key>NS.keys</key>
			<array>
				<dict>
					<key>CF$UID</key>
					<integer>3</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>1</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>2</integer>
				</dict>
			</array>
			<key>NS.objects</key>
			<array>
				<dict>
					<key>CF$UID</key>
					<integer>4</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>7</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>8</integer>
				</dict>
			</array>
		</dict>
		<integer>4</integer>
		<false/>
	</array>
</dict>
</plist>
"#;

#[test]
fn the_template_shape_is_what_plutil_writes() {
    assert_eq!(plist::write(&plist::parse(TEMPLATE).unwrap()), TEMPLATE);
}

#[test]
fn the_written_template_is_the_expected_one() {
    let mut root = plist::parse(TEMPLATE).unwrap();
    set_profile(&mut root, 4).unwrap();
    assert_eq!(plist::write(&root), PROFILE_4);
}

#[test]
fn another_profile_changes_only_the_appended_value() {
    let mut root = plist::parse(TEMPLATE).unwrap();
    set_profile(&mut root, 13).unwrap();
    assert_eq!(
        plist::write(&root),
        PROFILE_4.replace(
            "<integer>4</integer>\n\t\t<false/>",
            "<integer>13</integer>\n\t\t<false/>"
        )
    );
}

#[test]
fn every_settings_dictionary_is_set() {
    let mut root = plist::parse(TEMPLATE).unwrap();
    let Some(Value::Array(objects)) = root.get_mut("$objects") else {
        panic!("no $objects")
    };
    let copy = objects[6].clone();
    objects.push(copy);
    set_profile(&mut root, 4).unwrap();
    let Some(Value::Array(objects)) = root.get("$objects") else {
        panic!("no $objects")
    };
    assert_eq!(objects[6], objects[7]);
    assert_eq!(objects.len(), 10);
}

fn refusal(xml: &str) -> String {
    let mut root = plist::parse(xml).unwrap();
    let before = root.clone();
    let msg = set_profile(&mut root, 4).unwrap_err().to_string();
    assert_eq!(root, before, "a refused template is left as it was");
    msg
}

#[test]
fn a_template_without_the_setting_is_refused() {
    assert_eq!(
        refusal(&TEMPLATE.replace("counterscounterprofile", "other")),
        "the template has no counterscounterprofile setting"
    );
    assert_eq!(
        refusal(&TEMPLATE.replace("countersshaderprofiler", "other")),
        "the template has no countersshaderprofiler setting"
    );
    assert_eq!(
        refusal(
            &TEMPLATE
                .replace("counterscounterprofile", "other")
                .replace("countersshaderprofiler", "another")
        ),
        "the template has no counterscounterprofile setting"
    );
}

#[test]
fn a_template_that_is_not_an_archive_is_refused() {
    let mut not_archive = Value::Dict(Vec::new());
    assert_eq!(
        set_profile(&mut not_archive, 4).unwrap_err().to_string(),
        "the template has no $objects; it isn't the keyed archive expected"
    );
}

#[test]
fn a_dictionary_without_objects_is_refused() {
    assert_eq!(
        refusal(&TEMPLATE.replace("NS.objects", "NS.other")),
        "a settings dictionary has keys but no NS.objects"
    );
}

#[test]
fn a_dictionary_with_fewer_objects_than_keys_is_refused() {
    let short = TEMPLATE.replacen(
        "\t\t\t\t<dict>\n\t\t\t\t\t<key>CF$UID</key>\n\t\t\t\t\t<integer>5</integer>\n\t\t\t\t</dict>\n",
        "",
        1,
    );
    assert_ne!(short, TEMPLATE);
    assert_eq!(
        refusal(&short),
        "a settings dictionary has fewer objects than keys"
    );
}

pub(crate) fn named(names: &[&str]) -> Vec<Counter> {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| Counter {
            id: i as u32,
            name: n.to_string(),
            kind: Kind::Percentage,
            rings: 8,
            weighted: true,
        })
        .collect()
}

#[test]
fn the_profile_with_the_most_units_wins_then_the_smallest() {
    let m1_ultra_4 = named(&["ALU Utilization", "F32 Utilization", "F16 Utilization"]);
    let m1_ultra_0 = named(&[
        "ALU Limiter",
        "ALU Utilization",
        "F32 Utilization",
        "F16 Utilization",
    ]);
    let m4_max_13 = named(&[
        "F32 Utilization",
        "F16 Utilization",
        "Integer and Conditional Utilization",
        "Integer and Complex Utilization",
        "L1 Cache Utilization",
        "GPU Bandwidth",
    ]);
    assert_eq!(
        chosen(&[(0, m1_ultra_0.clone()), (4, m1_ultra_4.clone())]),
        Some(4)
    );
    assert_eq!(chosen(&[(4, m1_ultra_4.clone()), (0, m1_ultra_0)]), Some(4));
    assert_eq!(chosen(&[(4, m1_ultra_4), (13, m4_max_13)]), Some(13));
    let same = named(&["F32 Utilization"]);
    assert_eq!(
        chosen(&[(4, same.clone()), (13, same.clone()), (0, same)]),
        Some(4)
    );
    assert_eq!(
        chosen(&[(5, named(&["F16 Utilization"])), (6, Vec::new())]),
        None
    );
}

fn chosen(probed: &[(i64, Vec<Counter>)]) -> Option<i64> {
    choose(probed).map(|c| c.0)
}

#[test]
fn the_choice_is_the_probed_entry_with_its_counters() {
    let probed = [(4, named(&["F32 Utilization", "F16 Utilization"]))];
    assert_eq!(choose(&probed), Some(&probed[0]));
}

#[test]
fn nothing_probed_chooses_nothing() {
    assert_eq!(chosen(&[]), None);
}

#[test]
fn a_profile_without_f32_loses_however_many_units_it_has() {
    let rich = named(&[
        "F16 Utilization",
        "Integer and Conditional Utilization",
        "Integer and Complex Utilization",
        "L1 Cache Utilization",
    ]);
    assert_eq!(
        chosen(&[(1, rich), (2, named(&["F32 Utilization"]))]),
        Some(2)
    );
}

#[test]
fn the_m1_ultras_recorded_counters_choose_their_profile() {
    let info = counters(include_str!("../testdata/m1ultra_counter_info.xml").as_bytes()).unwrap();
    assert_eq!(chosen(&[(4, info)]), Some(4));
}

#[test]
fn the_cache_key_names_chip_cores_macos_and_xctrace() {
    let key = cache_key(
        "Apple M1 Ultra",
        Some(48),
        "26.6.2",
        "xctrace version 27.0 (27A266a)",
    );
    assert_eq!(
        key,
        "Apple M1 Ultra|48|26.6.2|xctrace version 27.0 (27A266a)"
    );
    assert_eq!(
        cache_key("Apple M4 Max", None, "27.0.1", "x"),
        "Apple M4 Max|?|27.0.1|x"
    );
    let others = [
        cache_key(
            "Apple M1 Max",
            Some(48),
            "26.6.2",
            "xctrace version 27.0 (27A266a)",
        ),
        cache_key(
            "Apple M1 Ultra",
            Some(64),
            "26.6.2",
            "xctrace version 27.0 (27A266a)",
        ),
        cache_key(
            "Apple M1 Ultra",
            Some(48),
            "26.6.3",
            "xctrace version 27.0 (27A266a)",
        ),
        cache_key(
            "Apple M1 Ultra",
            Some(48),
            "26.6.2",
            "xctrace version 27.1 (27A300)",
        ),
    ];
    assert!(others.iter().all(|k| *k != key));
}

#[test]
fn the_cache_round_trips_and_tolerates_garbage() {
    let mut c = BTreeMap::new();
    c.insert(
        "k".to_string(),
        Cached {
            profile: 4,
            counters: vec!["F32 Utilization".into()],
        },
    );
    let text = write_cache(&c).unwrap();
    assert_eq!(
        text,
        "{\n  \"k\": {\n    \"profile\": 4,\n    \"counters\": [\n      \"F32 Utilization\"\n    ]\n  }\n}"
    );
    assert_eq!(read_cache(Some(&text)), c);
    for bad in [
        "not json",
        "[]",
        "{\"k\": 4}",
        "{\"k\": {\"profile\": \"4\"}}",
        "",
    ] {
        assert!(read_cache(Some(bad)).is_empty(), "{bad}");
    }
    assert!(read_cache(None).is_empty());
    assert_eq!(write_cache(&BTreeMap::new()).unwrap(), "{}");
}

/// The landed template is a binary plist; plutil (macOS) converts it to XML first.
#[cfg(target_os = "macos")]
#[test]
fn the_landed_template_keeps_its_other_keys_and_identifiers() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/collect/apple/testdata/counters.tracetemplate"
    );
    let out = std::process::Command::new("plutil")
        .args(["-convert", "xml1", "-o", "-", path])
        .output()
        .unwrap();
    assert!(out.status.success());
    let mut root = plist::parse(&String::from_utf8(out.stdout).unwrap()).unwrap();
    let mut want = root.clone();
    let uid = |n: usize| Value::Dict(vec![("CF$UID".into(), Value::Integer(n as i128))]);
    let Some(Value::Array(objects)) = want.get_mut("$objects") else {
        panic!("no $objects");
    };
    let (profile, off) = (objects.len(), objects.len() + 1);
    objects.push(Value::Integer(13));
    objects.push(Value::Bool(false));
    // Dict 1202: slot 2 is the counter profile, slot 4 the shader profiler.
    let Some(Value::Array(slots)) = objects[1202].get_mut("NS.objects") else {
        panic!("no NS.objects in object 1202");
    };
    slots[2] = uid(profile);
    slots[4] = uid(off);
    set_profile(&mut root, 13).unwrap();
    assert_eq!(root, want);
}
