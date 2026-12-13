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

/// Ten rows of an M1 Ultra's gpu-counter-info export, F16 among them.
pub(in crate::collect::apple) const M1_ULTRA_INFO: &str = r##"<?xml version="1.0"?>
<trace-query-result>
<node xpath='/trace-toc[1]/run[1]/data[1]/table[86]'><schema name="gpu-counter-info" documentation="GPU Counter Info"><col><mnemonic>timestamp</mnemonic><name>Timestamp</name><engineering-type>event-time</engineering-type></col><col><mnemonic>counter-id</mnemonic><name>Counter ID</name><engineering-type>uint32</engineering-type></col><col><mnemonic>name</mnemonic><name>Name</name><engineering-type>gpu-counter-name</engineering-type></col><col><mnemonic>max-value</mnemonic><name>Max Value</name><engineering-type>uint64</engineering-type></col><col><mnemonic>accelerator-id</mnemonic><name>Accelerator ID</name><engineering-type>uint64</engineering-type></col><col><mnemonic>description</mnemonic><name>Description</name><engineering-type>string</engineering-type></col><col><mnemonic>group-index</mnemonic><name>Group Index</name><engineering-type>uint32</engineering-type></col><col><mnemonic>type</mnemonic><name>Type</name><engineering-type>string</engineering-type></col><col><mnemonic>ring-buffer-count</mnemonic><name>Ring Buffer Count</name><engineering-type>uint32</engineering-type></col><col><mnemonic>require-weighted-accumulation</mnemonic><name>Require Weighted Accumulation</name><engineering-type>boolean</engineering-type></col><col><mnemonic>sample-interval</mnemonic><name>Sample Interval</name><engineering-type>uint32</engineering-type></col></schema><row><event-time id="1" fmt="00:00.000.000">0</event-time><uint32 id="2" fmt="0">0</uint32><gpu-counter-name id="3" fmt="ALU Utilization">ALU Utilization</gpu-counter-name><uint64 id="4" fmt="100">100</uint64><uint64 id="5" fmt="4,294,971,672">4294971672</uint64><string id="6" fmt="ALU utilization">ALU utilization</string><uint32 ref="2"/><string id="7" fmt="Percentage">Percentage</string><uint32 id="8" fmt="8">8</uint32><boolean id="9" fmt="Yes">1</boolean><uint32 id="10" fmt="10000">10000</uint32></row>
<row><event-time ref="1"/><uint32 id="11" fmt="1">1</uint32><gpu-counter-name id="12" fmt="F32 Utilization">F32 Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="13" fmt="F32 utilization">F32 utilization</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="14" fmt="2">2</uint32><gpu-counter-name id="15" fmt="F16 Utilization">F16 Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="16" fmt="F16 utilization">F16 utilization</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="17" fmt="3">3</uint32><gpu-counter-name id="18" fmt="Texture Sample Utilization">Texture Sample Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="19" fmt="Texture sample utilization">Texture sample utilization</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="26" fmt="6">6</uint32><gpu-counter-name id="27" fmt="Texture Write Utilization">Texture Write Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="28" fmt="Texture write utilization">Texture write utilization</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="29" fmt="7">7</uint32><gpu-counter-name ref="27"/><uint64 ref="4"/><uint64 ref="5"/><string ref="28"/><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="44" fmt="13">13</uint32><gpu-counter-name id="45" fmt="GPU Last Level Cache Utilization">GPU Last Level Cache Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="46" fmt="GPU last level cache utilization">GPU last level cache utilization</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="47" fmt="14">14</uint32><gpu-counter-name id="48" fmt="GPU Read Bandwidth">GPU Read Bandwidth</gpu-counter-name><uint64 id="49" fmt="9,223,372,036">9223372036</uint64><uint64 ref="5"/><string id="50" fmt="Measures how much memory, in gigabytes per second, are read by the GPU from a memory external to the GPU (potentially main memory).">Measures how much memory, in gigabytes per second, are read by the GPU from a memory external to the GPU (potentially main memory).</string><uint32 ref="2"/><string id="51" fmt="Value">Value</string><uint32 ref="8"/><boolean id="52" fmt="No">0</boolean><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="53" fmt="15">15</uint32><gpu-counter-name id="54" fmt="GPU Write Bandwidth">GPU Write Bandwidth</gpu-counter-name><uint64 ref="49"/><uint64 ref="5"/><string id="55" fmt="Measures how much memory, in gigabytes per second, are written by the GPU to a memory external to the GPU (potentially main memory).">Measures how much memory, in gigabytes per second, are written by the GPU to a memory external to the GPU (potentially main memory).</string><uint32 ref="2"/><string ref="51"/><uint32 ref="8"/><boolean ref="52"/><uint32 ref="10"/></row>
<row><event-time ref="1"/><uint32 id="56" fmt="16">16</uint32><gpu-counter-name id="57" fmt="MMU Utilization">MMU Utilization</gpu-counter-name><uint64 ref="4"/><uint64 ref="5"/><string id="58" fmt="Measures the time during which GPU performs read and write requests through MMU due to last level cache misses as a percentage of peak MMU performance">Measures the time during which GPU performs read and write requests through MMU due to last level cache misses as a percentage of peak MMU performance</string><uint32 ref="2"/><string ref="7"/><uint32 ref="8"/><boolean ref="9"/><uint32 ref="10"/></row>
</node><node xpath='/trace-toc[1]/run[1]/data[1]/table[87]'></node></trace-query-result>
"##;

pub(in crate::collect::apple) fn without_f16() -> String {
    let at = M1_ULTRA_INFO.find("F16 Utilization").unwrap();
    let from = M1_ULTRA_INFO[..at].rfind("<row>").unwrap();
    let to = at + M1_ULTRA_INFO[at..].find("</row>").unwrap() + "</row>\n".len();
    format!("{}{}", &M1_ULTRA_INFO[..from], &M1_ULTRA_INFO[to..])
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
    let info = counters(M1_ULTRA_INFO.as_bytes()).unwrap();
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
