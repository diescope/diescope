use super::*;

#[rustfmt::skip]
fn facts(xcode: Probe<xctrace::Xcode>, template: Option<bool>) -> Vec<Line> {
    let known = xcode.is_ok();
    let template = template.map(|found| ("/t".into(), found));
    lines(&Facts { gpu: "M4", xcode, template, profile: known, peak: known.then_some(546.0) })
}

#[test]
#[rustfmt::skip]
fn the_five_lines_and_their_fixes_follow_the_probes() {
    let x = || xctrace::Xcode { developer: "/X".into(), xctrace: "xctrace 27".into() };
    let note = |t: &str| Line::ok(format!("note: {t}"));
    let gpu = || Line::ok("M4: GPU-Util through IOReport");
    let nobw = "no published memory bandwidth: DIE-Util has no External memory unit";
    let lost = Line::missing("Xcode has no Metal System Trace template at /t", SELECT);
    assert_eq!(facts(Ok(x()), Some(true)), [gpu(), Line::ok("xctrace 27, Xcode at /X"),
        Line::ok("Metal System Trace template found"), note("a counter profile is cached"),
        note("published memory bandwidth: 546 GB/s")]);
    assert_eq!(facts(Err("no xctrace".into()), None), [gpu(),
        Line::missing("no xctrace", SELECT), note("no cached counter profile"), note(nobw)]);
    assert_eq!(facts(Ok(x()), Some(false))[2], lost);
}
