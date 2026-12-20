use super::*;

fn section_for(v: Vendor) -> Section {
    let heading = match v {
        Vendor::Nvidia => "NVIDIA heading",
        Vendor::Amd => "AMD heading",
        Vendor::Apple => "Apple heading",
    };
    Section::new(heading, vec![Line::ok(format!("{v:?} ok"))])
}

fn headings(found: &[Vendor]) -> Vec<&'static str> {
    sections(found, section_for)
        .iter()
        .map(|s| s.heading)
        .collect()
}

#[test]
fn sections_follow_the_drivers_present() {
    assert_eq!(vendors(true, false, false), [Vendor::Nvidia]);
    assert_eq!(vendors(false, true, false), [Vendor::Amd]);
    assert_eq!(vendors(false, false, true), [Vendor::Apple]);
    assert_eq!(vendors(true, true, false), [Vendor::Nvidia, Vendor::Amd]);
    assert_eq!(
        headings(&vendors(true, true, false)),
        ["NVIDIA heading", "AMD heading"]
    );
}

#[test]
fn a_machine_with_no_driver_is_one_failing_section() {
    let s = sections(&vendors(false, false, false), section_for);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].heading, "No GPU");
    assert_eq!(s[0].lines[0].text, NO_GPU);
    assert_eq!(exit_code(&s), ExitCode::FAILURE);
}

#[test]
fn two_sections_render_in_order() {
    let found = vendors(true, true, false);
    let out = render(&sections(&found, section_for), &found);
    assert_eq!(
        out,
        format!(
            "NVIDIA heading\n  ok       Nvidia ok\n\nAMD heading\n  ok       Amd ok\n\n{MIXED}\n"
        )
    );
}

#[test]
fn only_a_box_with_both_nvidia_and_amd_says_which_run_opens() {
    for found in [vendors(true, false, true), vendors(false, true, true)] {
        assert!(!render(&sections(&found, section_for), &found).contains(MIXED));
    }
}

#[test]
fn a_note_prints_as_a_note_and_passes() {
    let s = [Section::new("H", vec![Line::ok("a"), Line::note("b")])];
    assert_eq!(render(&s, &[]), "H\n  ok       a\n  note     b\n");
    assert_eq!(exit_code(&s), ExitCode::SUCCESS);
}

/// `CAP_PERFMON` is bit 38, past the 32 bits older code kept the set in.
#[test]
fn cap_perfmon_is_bit_38_of_the_effective_set() {
    let status = |eff: &str| format!("CapEff:\t{eff}\n");
    assert!(has_cap(&status("0000004000000000"), CAP_PERFMON));
    assert!(!has_cap(&status("0000000000200000"), CAP_PERFMON));
    assert!(!has_cap(&status("0000004000000000"), CAP_SYS_ADMIN));
}
