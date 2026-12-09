use super::super::xctrace_template::tests::named;
use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

fn live() -> bool {
    let on =
        std::env::var_os("DIESCOPE_APPLE_GPU_TESTS").is_some_and(|v| !v.is_empty() && v != "0");
    if !on {
        eprintln!("DIESCOPE_APPLE_GPU_TESTS is not set; skipping");
    }
    on
}

/// A new empty folder for one test, removed by the test.
fn temp(test: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "diescope-xtest-{}-{}-{test}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn words(cmd: &Command) -> Vec<String> {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// What `xcode-select -p` prints on a Mac with the Command Line Tools and no Xcode.
const TOOLS_ONLY: &str = "/Library/Developer/CommandLineTools\n";
const XCODE_PATH: &str = "/Applications/Xcode.app/Contents/Developer\n";

fn failed(what: &str) -> Result<String> {
    bail!("{what}")
}

#[test]
fn a_mac_with_the_command_line_tools_only_says_what_it_needs() {
    let e = xcode_from(
        || Ok(TOOLS_ONLY.trim().to_string()),
        || failed("xcrun exited with exit status: 72"),
    )
    .err()
    .unwrap();
    assert_eq!(
        format!("diescope: {e:#}"),
        "diescope: xctrace isn't available (xcode-select -p gives \
         /Library/Developer/CommandLineTools): chip counters on Apple need full Xcode"
    );
}

#[test]
fn xcode_is_the_developer_directory_and_the_xctrace_line() {
    let x = xcode_from(
        || Ok(XCODE_PATH.to_string()),
        || Ok("xctrace version 27.0 (27A266a)\n".to_string()),
    )
    .unwrap();
    assert_eq!(
        x.developer,
        PathBuf::from("/Applications/Xcode.app/Contents/Developer")
    );
    assert_eq!(x.xctrace, "xctrace version 27.0 (27A266a)");
}

#[test]
fn a_failing_xcode_select_is_named() {
    let e = xcode_from(|| failed("no such command"), || Ok(String::new()))
        .err()
        .unwrap();
    assert_eq!(
        format!("{e:#}"),
        "couldn't run xcode-select: no such command"
    );
}

#[test]
fn xcode_is_not_asked_for_xctrace_when_xcode_select_fails() {
    let mut asked = false;
    let _ = xcode_from(
        || failed("x"),
        || {
            asked = true;
            Ok(String::new())
        },
    );
    assert!(!asked);
}

#[test]
fn the_stock_template_is_beside_the_developer_directory() {
    let x = Xcode {
        developer: PathBuf::from("/Applications/Xcode.app/Contents/Developer"),
        xctrace: String::new(),
    };
    assert_eq!(
        stock_template(&x),
        PathBuf::from(
            "/Applications/Xcode.app/Contents/Developer/../Applications/Instruments.app/\
             Contents/Packages/GPU.instrdst/Contents/Templates/Metal System Trace.tracetemplate"
        )
    );
}

#[test]
fn the_record_command_is_the_one_the_october_captures_ran() {
    let cmd = record(
        Path::new("/t/p4.tracetemplate"),
        Duration::from_secs(10),
        Path::new("/o/run.trace"),
    );
    assert_eq!(
        words(&cmd),
        [
            "xcrun",
            "xctrace",
            "record",
            "--template",
            "/t/p4.tracetemplate",
            "--instrument",
            "Metal GPU Counters",
            "--all-processes",
            "--no-prompt",
            "--time-limit",
            "10000ms",
            "--output",
            "/o/run.trace",
        ]
    );
}

#[test]
fn the_record_time_limit_is_in_milliseconds_and_never_zero() {
    let limit = |d: Duration| {
        let w = words(&record(Path::new("t"), d, Path::new("o")));
        w[w.iter().position(|a| a == "--time-limit").unwrap() + 1].clone()
    };
    assert_eq!(limit(Duration::from_millis(1500)), "1500ms");
    assert_eq!(limit(Duration::from_secs(1)), "1000ms");
    assert_eq!(limit(Duration::ZERO), "1ms");
    assert_eq!(limit(Duration::from_micros(400)), "1ms");
}

#[test]
fn the_export_command_names_the_run_and_the_table() {
    let cmd = export_command(Path::new("/o/run.trace"), Some("gpu-counter-info"));
    assert_eq!(
        words(&cmd),
        [
            "xcrun",
            "xctrace",
            "export",
            "--input",
            "/o/run.trace",
            "--xpath",
            "/trace-toc/run[@number=\"1\"]/data/table[@schema=\"gpu-counter-info\"]",
        ]
    );
}

#[test]
fn the_export_command_without_a_schema_asks_for_the_toc() {
    let cmd = export_command(Path::new("/o/run.trace"), None);
    assert_eq!(
        words(&cmd),
        [
            "xcrun",
            "xctrace",
            "export",
            "--input",
            "/o/run.trace",
            "--toc"
        ]
    );
}

#[test]
fn an_export_goes_to_its_file_and_the_caller_sees_the_command_after_it_starts() {
    let dir = temp("export");
    let out = dir.join("out.xml");
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "echo table"]);
    let mut seen = Vec::new();
    export_to(cmd, "an export", &out, Duration::from_secs(30), |c| {
        seen = words(c);
        assert!(out.exists());
    })
    .unwrap();
    assert_eq!(seen, ["sh", "-c", "echo table"]);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "table\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_export_says_which_and_how() {
    let dir = temp("export-fail");
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "exit 3"]);
    let e = export_to(
        cmd,
        "xctrace export of the TOC",
        &dir.join("o"),
        Duration::from_secs(30),
        |_| {},
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        "xctrace export of the TOC exited with exit status: 3"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_slow_export_is_stopped() {
    let dir = temp("export-slow");
    let mut cmd = Command::new("sleep");
    cmd.arg("30");
    let e = export_to(cmd, "an export", &dir.join("o"), Duration::ZERO, |_| {}).unwrap_err();
    assert_eq!(e.to_string(), "an export took over 0 s and was stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_export_that_cannot_start_never_shows_its_command() {
    let dir = temp("export-nostart");
    let mut shown = false;
    let e = export_to(
        Command::new("/diescope/no/such/tool"),
        "an export",
        &dir.join("o"),
        Duration::from_secs(30),
        |_| shown = true,
    )
    .unwrap_err();
    assert!(!shown);
    let io = e.downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_export_into_a_missing_folder_is_refused_before_it_runs() {
    let dir = temp("export-nofolder");
    let mut shown = false;
    let e = export_to(
        Command::new("true"),
        "an export",
        &dir.join("missing").join("o"),
        Duration::from_secs(30),
        |_| shown = true,
    )
    .unwrap_err();
    assert!(!shown);
    let io = e.downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tool_call_gives_its_trimmed_output() {
    let out = output(Command::new("sh").args(["-c", "echo '  hello  '"])).unwrap();
    assert_eq!(out, "hello");
}

#[test]
fn a_tool_call_that_fails_says_so() {
    let e = output(Command::new("sh").args(["-c", "echo x; exit 4"])).unwrap_err();
    assert!(e.to_string().ends_with("exited with exit status: 4"), "{e}");
    let e = run(Command::new("sh").args(["-c", "exit 5"])).unwrap_err();
    assert!(e.to_string().ends_with("exited with exit status: 5"), "{e}");
    assert!(output(&mut Command::new("/diescope/no/such/tool")).is_err());
    assert!(run(&mut Command::new("/diescope/no/such/tool")).is_err());
}

#[test]
fn a_status_is_the_exit_status() {
    assert!(status(&mut Command::new("true")).unwrap().success());
    assert_eq!(
        status(Command::new("sh").args(["-c", "exit 7"]))
            .unwrap()
            .code(),
        Some(7)
    );
}

#[test]
fn scratch_files_are_removed_when_their_holder_ends() {
    let dir = temp("scratch-drop");
    let f = dir.join("x.edit.xml");
    std::fs::write(&f, "x").unwrap();
    drop(Scratch(f.clone()));
    assert!(!f.exists());
    drop(Scratch(dir.join("never-made")));
    let _ = std::fs::remove_dir_all(&dir);
}

fn fake_xcode(dir: &Path) -> Xcode {
    Xcode {
        developer: dir.join("Developer"),
        xctrace: "xctrace version 27.0 (27A266a)".into(),
    }
}

#[test]
fn a_missing_stock_template_is_named() {
    let dir = temp("no-stock");
    let x = fake_xcode(&dir);
    let e = write_template(&x, 4, &dir.join("t.tracetemplate")).unwrap_err();
    assert_eq!(
        e.to_string(),
        format!(
            "Xcode has no Metal System Trace template at {}",
            stock_template(&x).display()
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_template_path_without_a_name_is_refused() {
    let dir = temp("no-name");
    let x = fake_xcode(&dir);
    let stock = stock_template(&x);
    std::fs::create_dir_all(stock.parent().unwrap()).unwrap();
    std::fs::write(&stock, "x").unwrap();
    let e = write_template(&x, 4, Path::new("..")).unwrap_err();
    assert_eq!(e.to_string(), "a template path without a name");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stock_template_plutil_cannot_read_is_refused_and_leaves_nothing() {
    let dir = temp("bad-stock");
    let x = fake_xcode(&dir);
    let stock = stock_template(&x);
    std::fs::create_dir_all(stock.parent().unwrap()).unwrap();
    std::fs::write(&stock, "not a property list").unwrap();
    let out = dir.join("t.tracetemplate");
    let e = write_template(&x, 4, &out).unwrap_err();
    assert_eq!(e.to_string(), "plutil couldn't read the stock template");
    assert!(!out.exists());
    assert!(!dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stock template cut to what `set_profile` touches, as plutil writes it.
const STOCK_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>$objects</key>
	<array>
		<string>$null</string>
		<string>counterscounterprofile</string>
		<string>countersshaderprofiler</string>
		<integer>0</integer>
		<true/>
		<dict>
			<key>NS.keys</key>
			<array>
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
					<integer>3</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>4</integer>
				</dict>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#;

/// `STOCK_XML` with profile 13 set: the 13 and the false appended as objects 6 and 7, and
/// the two settings repointed at them.
const WITH_PROFILE_13: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>$objects</key>
	<array>
		<string>$null</string>
		<string>counterscounterprofile</string>
		<string>countersshaderprofiler</string>
		<integer>0</integer>
		<true/>
		<dict>
			<key>NS.keys</key>
			<array>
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
					<integer>6</integer>
				</dict>
				<dict>
					<key>CF$UID</key>
					<integer>7</integer>
				</dict>
			</array>
		</dict>
		<integer>13</integer>
		<false/>
	</array>
</dict>
</plist>
"#;

fn installed(dir: &Path, stock_text: &str) -> Xcode {
    let x = fake_xcode(dir);
    let stock = stock_template(&x);
    std::fs::create_dir_all(stock.parent().unwrap()).unwrap();
    std::fs::write(&stock, stock_text).unwrap();
    x
}

fn copy(_format: &str, out: &Path, input: &Path) -> Result<()> {
    std::fs::copy(input, out)?;
    Ok(())
}

#[test]
fn the_written_template_is_the_whole_expected_one() {
    let dir = temp("whole");
    let x = installed(&dir, STOCK_XML);
    let out = dir.join("t.tracetemplate");
    write_template_with(&x, 13, &out, copy).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), WITH_PROFILE_13);
    assert!(!dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_conversions_are_xml_then_binary_in_that_order() {
    let dir = temp("order");
    let x = installed(&dir, STOCK_XML);
    let out = dir.join("t.tracetemplate");
    let seen = std::cell::RefCell::new(Vec::new());
    write_template_with(&x, 4, &out, |format, to, from| {
        seen.borrow_mut()
            .push((format.to_string(), to.to_path_buf(), from.to_path_buf()));
        copy(format, to, from)
    })
    .unwrap();
    let edit = dir.join("t.tracetemplate.edit.xml");
    assert_eq!(
        *seen.borrow(),
        [
            ("xml1".to_string(), edit.clone(), stock_template(&x)),
            ("binary1".to_string(), out, edit),
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_first_conversion_is_named_and_leaves_nothing() {
    let dir = temp("first-fails");
    let x = installed(&dir, STOCK_XML);
    let out = dir.join("t.tracetemplate");
    let e = write_template_with(&x, 13, &out, |_, to, _| {
        std::fs::write(to, "half")?;
        bail!("plutil exited with exit status: 1")
    })
    .unwrap_err();
    assert_eq!(
        format!("{e:#}"),
        "plutil couldn't read the stock template: plutil exited with exit status: 1"
    );
    assert!(!out.exists() && !dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_second_conversion_is_named_and_cleans_the_scratch_file() {
    let dir = temp("second-fails");
    let x = installed(&dir, STOCK_XML);
    let out = dir.join("t.tracetemplate");
    let e = write_template_with(&x, 13, &out, |format, to, from| {
        if format == "xml1" {
            return copy(format, to, from);
        }
        bail!("plutil exited with exit status: 1")
    })
    .unwrap_err();
    assert_eq!(
        format!("{e:#}"),
        "plutil couldn't write the template: plutil exited with exit status: 1"
    );
    assert!(!out.exists());
    assert!(!dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stock_template_that_is_not_a_plist_this_reads_is_refused_and_leaves_nothing() {
    let dir = temp("not-plist");
    let x = installed(&dir, "<plist><data>AAAA</data></plist>");
    let out = dir.join("t.tracetemplate");
    let e = write_template_with(&x, 4, &out, copy).unwrap_err();
    assert_eq!(e.to_string(), "the stock template isn't a plist this reads");
    assert!(!out.exists() && !dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stock_template_without_the_setting_is_refused_and_leaves_nothing() {
    let dir = temp("no-setting");
    let x = installed(&dir, &STOCK_XML.replace("counterscounterprofile", "other"));
    let out = dir.join("t.tracetemplate");
    let e = write_template_with(&x, 4, &out, copy).unwrap_err();
    assert_eq!(
        e.to_string(),
        "the template has no counterscounterprofile setting"
    );
    assert!(!out.exists() && !dir.join("t.tracetemplate.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_already_at_the_scratch_path_is_left_alone() {
    let dir = temp("in-the-way");
    let x = installed(&dir, STOCK_XML);
    let edit = dir.join("t.tracetemplate.edit.xml");
    std::fs::write(&edit, "someone else's").unwrap();
    let e = write_template_with(&x, 4, &dir.join("t.tracetemplate"), copy).unwrap_err();
    assert_eq!(e.to_string(), format!("{} is in the way", edit.display()));
    assert_eq!(std::fs::read_to_string(&edit).unwrap(), "someone else's");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
mod plutil {
    use super::*;

    fn as_xml(binary: &Path) -> String {
        output(
            Command::new("plutil")
                .args(["-convert", "xml1", "-o", "-"])
                .arg(binary),
        )
        .unwrap()
    }

    #[test]
    fn a_written_template_is_binary_and_is_the_expected_one() {
        let dir = temp("plutil");
        let x = installed(&dir, STOCK_XML);
        let out = dir.join("t.tracetemplate");
        write_template(&x, 13, &out).unwrap();
        assert!(std::fs::read(&out).unwrap().starts_with(b"bplist00"));
        assert_eq!(
            plist::parse(&as_xml(&out)).unwrap(),
            plist::parse(WITH_PROFILE_13).unwrap()
        );
        assert!(!dir.join("t.tracetemplate.edit.xml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_output_named_like_the_scratch_file_does_not_collide() {
        let dir = temp("plutil-xml");
        let x = installed(&dir, STOCK_XML);
        write_template(&x, 4, &dir.join("t.xml")).unwrap();
        assert!(dir.join("t.xml").is_file());
        assert!(!dir.join("t.xml.edit.xml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plutil_failing_to_write_the_output_is_named_and_cleans_up() {
        let dir = temp("plutil-nowrite");
        let x = installed(&dir, STOCK_XML);
        let out = dir.join("t.tracetemplate");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("keep"), "x").unwrap();
        let e = write_template(&x, 4, &out).unwrap_err();
        assert_eq!(e.to_string(), "plutil couldn't write the template");
        assert!(!dir.join("t.tracetemplate.edit.xml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn the_cache_folder_is_xdg_then_home() {
    let os = |s: &str| Some(OsString::from(s));
    assert_eq!(
        cache_dir_in(os("/x"), os("/h")),
        Some(PathBuf::from("/x/diescope"))
    );
    assert_eq!(
        cache_dir_in(None, os("/h")),
        Some(PathBuf::from("/h/.cache/diescope"))
    );
    assert_eq!(cache_dir_in(None, None), None);
}

const SOON: Duration = Duration::from_millis(100);

fn taken(path: &Path, wait: Duration) -> Lock {
    Lock::take(path, wait)
        .unwrap()
        .expect("this filesystem has locks")
}

#[test]
fn a_lock_is_held_until_dropped_and_the_file_stays() {
    let dir = temp("lock");
    let path = dir.join("l");
    let lock = taken(&path, Duration::from_secs(5));
    assert!(Lock::take(&path, SOON).is_err());
    drop(lock);
    assert!(path.exists());
    drop(taken(&path, Duration::from_secs(5)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_run_waits_for_the_lock_then_takes_it() {
    let dir = temp("lock-wait");
    let path = dir.join("l");
    let first = taken(&path, Duration::from_secs(30));
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        drop(first);
    });
    let started = Instant::now();
    let second = taken(&path, Duration::from_secs(30));
    assert!(started.elapsed() >= Duration::from_millis(500));
    release.join().unwrap();
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lock_that_stays_held_gives_up_after_the_wait() {
    let dir = temp("lock-give-up");
    let path = dir.join("l");
    let _held = taken(&path, Duration::from_secs(30));
    let e = Lock::take(&path, SOON).err().unwrap();
    assert_eq!(
        e.to_string(),
        "another diescope has been probing for over 0 s"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_holder_longer_lived_than_any_age_limit_keeps_its_lock() {
    let dir = temp("lock-long-lived");
    let path = dir.join("l");
    let held = taken(&path, Duration::from_secs(30));
    let old = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(Lock::take(&path, SOON).is_err());
    assert!(Lock::take(&path, SOON).is_err());
    drop(held);
    drop(taken(&path, SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lock_file_left_by_a_dead_run_is_simply_taken() {
    let dir = temp("lock-left");
    let path = dir.join("l");
    let left = std::fs::File::create(&path).unwrap();
    left.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    drop(left);
    drop(taken(&path, SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lock_that_cannot_be_opened_fails_at_once_and_says_so() {
    let dir = temp("lock-unopenable");
    let started = Instant::now();
    let in_missing = dir.join("missing").join("l");
    let e = Lock::take(&in_missing, Duration::from_secs(30))
        .err()
        .unwrap();
    assert_eq!(e.to_string(), "couldn't take the profile cache's lock");
    let a_folder = dir.join("folder");
    std::fs::create_dir(&a_folder).unwrap();
    let e = Lock::take(&a_folder, Duration::from_secs(30))
        .err()
        .unwrap();
    assert_eq!(e.to_string(), "couldn't take the profile cache's lock");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(a_folder.is_dir());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_these_failures_mean_the_filesystem_has_no_locks() {
    for no_locks in [libc::ENOLCK, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS] {
        assert!(lacks_locks(no_locks), "{no_locks}");
    }
    for held_or_broken in [libc::EWOULDBLOCK, libc::EACCES, libc::EBADF, libc::EINTR] {
        assert!(!lacks_locks(held_or_broken), "{held_or_broken}");
    }
}

#[test]
fn the_pid_is_read_from_the_exact_scratch_name_only() {
    assert_eq!(scratch_pid("diescope-xctrace-123-456789"), Some(123));
    let made = scratch_dir().unwrap();
    let name = made.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(scratch_pid(&name), Some(std::process::id()));
    let _ = std::fs::remove_dir_all(&made);
    for lookalike in [
        "diescope-xctrace-123",
        "diescope-xctrace-123-",
        "diescope-xctrace--5",
        "diescope-xctrace-123-backup",
        "diescope-xctrace-123-456-backup",
        "diescope-xctrace-123-456-",
        "diescope-xctrace-123-4a",
        "diescope-xctrace--123-456",
        "diescope-xctrace-+123-456",
        "diescope-xctrace-abc-1",
        "diescope-xctrace-99999999999-1",
        "diescope-xctrace-",
        "diescope-other-123-1",
        "xctrace-123-1",
        "old-diescope-xctrace-123-1",
    ] {
        assert_eq!(scratch_pid(lookalike), None, "{lookalike}");
    }
}

#[test]
fn a_sweep_removes_only_this_tools_folders_whose_process_is_gone() {
    let root = temp("sweep");
    let make = |name: &str| {
        let d = root.join(name);
        std::fs::create_dir_all(d.join("p4.trace")).unwrap();
        d
    };
    let gone = make("diescope-xctrace-1001-5");
    let marked = make("diescope-xctrace-1004-5");
    std::fs::write(marked.join(KEEP_MARK), "").unwrap();
    let alive_pid = make("diescope-xctrace-1002-5");
    let mine = make("diescope-xctrace-1003-5");
    let others: Vec<PathBuf> = [
        "diescope-calibrate-1001-5",
        "diescope-xctrace-abc-5",
        "diescope-xctrace-1001",
        "diescope-xctrace-1001-backup",
        "diescope-xctrace-1001-5-backup",
        "Documents",
    ]
    .into_iter()
    .map(make)
    .collect();
    let file = root.join("diescope-xctrace-1001-6");
    std::fs::write(&file, "x").unwrap();
    let target = temp("sweep-target");
    std::fs::write(target.join("precious"), "x").unwrap();
    let link = root.join("diescope-xctrace-1001-7");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let left = sweep(&root, 1003, |pid| pid == 1002);
    assert_eq!(left, std::slice::from_ref(&marked));
    assert!(!gone.exists());
    for kept in [&marked, &alive_pid, &mine, &file, &link]
        .into_iter()
        .chain(&others)
    {
        assert!(kept.symlink_metadata().is_ok(), "{}", kept.display());
    }
    assert!(target.join("precious").exists());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&target);
}

#[test]
fn a_sweep_of_a_missing_folder_does_nothing() {
    assert!(sweep(Path::new("/diescope/no/such/folder"), 1, |_| false).is_empty());
}

#[test]
fn scratch_folders_are_swept_only_once_their_process_is_gone() {
    assert!(alive(std::process::id()));
    let mut c = Command::new("true").spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    assert!(!alive(pid));
    let ours = scratch_dir().unwrap();
    let dead = std::env::temp_dir().join(format!("diescope-xctrace-{pid}-1"));
    std::fs::create_dir_all(&dead).unwrap();
    sweep_stale();
    assert!(ours.exists() && !dead.exists());
    let _ = std::fs::remove_dir_all(&ours);
}

#[test]
fn a_sweep_names_the_records_earlier_captures_retained() {
    let mut c = Command::new("true").spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    let kept = std::env::temp_dir().join(format!("diescope-xctrace-{pid}-2"));
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join(KEEP_MARK), "").unwrap();
    crate::collect::SAID.with(|s| s.borrow_mut().clear());
    sweep_stale();
    let said = crate::collect::SAID.with(|s| s.borrow().clone());
    let _ = std::fs::remove_dir_all(&kept);
    let line = format!(
        "diescope: retained xctrace records from earlier captures: {}",
        kept.display()
    );
    assert!(
        said.iter()
            .any(|m| m.contains(&line[..60]) && m.contains(&kept.display().to_string())),
        "{said:?}"
    );
}

#[test]
fn a_pid_too_large_for_the_system_is_not_alive() {
    assert!(!alive(u32::MAX));
}

#[test]
fn a_process_is_running_until_it_exits_even_before_it_is_reaped() {
    let mut sleeper = Command::new("sleep").arg("30").spawn().unwrap();
    assert!(running(sleeper.id()));
    let mut done = Command::new("true").spawn().unwrap();
    let started = Instant::now();
    while running(done.id()) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "true never ended"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    done.wait().unwrap();
    sleeper.kill().unwrap();
    sleeper.wait().unwrap();
    assert!(!running(sleeper.id()));
}

#[test]
fn a_hung_command_is_stopped() {
    let mut child = Command::new("sleep").arg("30").spawn().unwrap();
    let e = wait(&mut child, Duration::from_millis(200), "sleep").unwrap_err();
    assert_eq!(e.to_string(), "sleep took over 0 s and was stopped");
    use std::os::unix::process::ExitStatusExt;
    let status = child.try_wait().unwrap().expect("the child has ended");
    assert!(status.signal().is_some(), "{status:?}");
}

#[test]
fn a_command_that_ends_in_time_gives_its_status() {
    let mut child = Command::new("true").spawn().unwrap();
    assert!(wait(&mut child, Duration::from_secs(30), "true")
        .unwrap()
        .success());
}

#[test]
fn a_stopped_command_that_ignores_sigint_is_killed_after_the_grace() {
    let mut child = Command::new("sh")
        .args(["-c", "trap '' INT; sleep 30"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    interrupt(&mut child, Duration::from_millis(400));
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert!(child.try_wait().unwrap().is_some());
}

#[test]
fn scratch_folders_are_unique_and_empty() {
    let a = scratch_dir().unwrap();
    let b = scratch_dir().unwrap();
    assert_ne!(a, b);
    let held: Vec<_> = std::fs::read_dir(&a).unwrap().flatten().collect();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].file_name(), KEEP_MARK);
    let name = a.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(scratch_pid(&name), Some(std::process::id()));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn the_stock_template_round_trips_here() {
    if !live() {
        return;
    }
    let x = xcode().unwrap();
    let dir = scratch_dir().unwrap();
    let xml = dir.join("stock.xml");
    run(Command::new("plutil")
        .args(["-convert", "xml1", "-o"])
        .arg(&xml)
        .arg(stock_template(&x)))
    .unwrap();
    let text = std::fs::read_to_string(&xml).unwrap();
    let mut root = plist::parse(&text).unwrap();
    assert!(
        plist::write(&root) == text,
        "the stock template doesn't round-trip"
    );
    tpl::set_profile(&mut root, 4).unwrap();
    write_template(&x, 4, &dir.join("t.xml")).unwrap();
    assert!(dir.join("t.xml").is_file());
    assert!(!dir.join("t.xml.edit.xml").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn full_xcode_is_found_here() {
    if !live() {
        return;
    }
    let x = xcode().unwrap();
    assert!(stock_template(&x).is_file());
    assert!(x.xctrace.starts_with("xctrace version"), "{}", x.xctrace);
}

const M1_ULTRA_INFO: &str = include_str!("../testdata/m1ultra_counter_info.xml");

#[test]
fn the_probe_tries_each_candidate_in_order_and_keeps_why_one_gave_none() {
    let mut tried = Vec::new();
    let probed = probe_with(&[4, 13, 0], |p| {
        tried.push(p);
        Ok((
            if p == 13 {
                Candidate::Refused("no".into())
            } else {
                Candidate::Counters(named(&["F32 Utilization"]))
            },
            Load::Ok,
        ))
    })
    .unwrap();
    assert_eq!(tried, [4, 13, 0]);
    assert_eq!(
        probed.found.iter().map(|(p, _)| *p).collect::<Vec<_>>(),
        [4, 0]
    );
    assert_eq!(probed.refused, [(13, "no".to_string())]);
}

#[test]
fn a_broken_recording_fails_the_probe_and_stops_it() {
    let mut tried = Vec::new();
    let e = probe_with(&[4, 13, 0], |p| {
        tried.push(p);
        if p == 13 {
            bail!("xctrace died")
        }
        Ok((Candidate::Counters(Vec::new()), Load::Ok))
    })
    .err()
    .unwrap();
    assert_eq!(e.to_string(), "xctrace died");
    assert_eq!(tried, [4, 13]);
}

#[test]
fn the_recorded_counter_table_reads_as_counters() {
    let Candidate::Counters(cs) = read_info(M1_ULTRA_INFO.as_bytes()) else {
        panic!("refused")
    };
    assert_eq!(cs.len(), 17);
}

fn table_head() -> &'static str {
    let at = M1_ULTRA_INFO.find("<row>").unwrap();
    &M1_ULTRA_INFO[..at]
}

fn idle_p13() -> String {
    format!("{}</node></trace-query-result>\n", table_head())
}

fn idle_one_row() -> String {
    let from = M1_ULTRA_INFO.find("<row>").unwrap();
    let to = from + M1_ULTRA_INFO[from..].find("</row>").unwrap() + "</row>".len();
    format!("{}\n</node></trace-query-result>\n", &M1_ULTRA_INFO[..to])
}

#[test]
fn a_table_with_columns_and_no_rows_is_empty_not_refused() {
    assert_eq!(read_info(idle_p13().as_bytes()), Candidate::Empty);
    assert!(matches!(read_info(idle_one_row().as_bytes()), Candidate::Counters(c) if c.len() == 1));
}

#[test]
fn an_empty_candidate_among_refused_ones_is_named_with_what_to_do() {
    let probed = probe_with(&[4, 13, 0], |p| {
        Ok((
            match p {
                13 => read_info(idle_p13().as_bytes()),
                _ => Candidate::Refused("xctrace says it isn't supported".into()),
            },
            Load::Ok,
        ))
    })
    .unwrap();
    assert_eq!(probed.empty, [13]);
    assert_eq!(probed.refused.len(), 2);
    assert!(probed.found.is_empty());
    assert!(tpl::choose(&probed.found).is_none());
    let why = no_profile("Apple M4 Max", &probed);
    assert!(
        why.starts_with(
            "no counter profile on Apple M4 Max gives F32 Utilization (tried [4, 13, 0, 1, 2, 3])"
        ),
        "{why}"
    );
    assert!(
        why.contains("; profile 4: xctrace says it isn't supported"),
        "{why}"
    );
    assert!(
        why.contains("; profile 13: its counter table held no rows"),
        "{why}"
    );
    assert!(
        why.ends_with("if the GPU was idle then, start the GPU work first and run again"),
        "{why}"
    );
}

struct Failing;

impl std::io::Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("disk gone"))
    }
}

#[test]
fn an_export_that_cannot_be_read_is_refused_with_the_reason() {
    let read = std::io::BufReader::new(Failing);
    assert_eq!(
        read_info(read),
        Candidate::Refused("its counter table was refused: disk gone".into())
    );
}

#[test]
fn a_truncated_schema_or_row_opening_is_never_empty() {
    let idle = idle_p13();
    let schema_end = idle.find("</schema>").unwrap();
    for cut in [&idle[..schema_end / 2], &idle[..schema_end]] {
        assert!(
            matches!(read_info(cut.as_bytes()), Candidate::Refused(_)),
            "{cut}"
        );
    }
    let one = idle_one_row();
    let row_open = one.find("<row").unwrap();
    let why = match read_info(&one.as_bytes()[..row_open + 3]) {
        Candidate::Refused(why) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains("the export ends inside row"), "{why}");
}

#[test]
fn a_failed_probe_leaves_its_record_in_the_kept_folder() {
    let dir = temp("probe-record");
    let mut kept = None;
    let said = Default::default();
    let e = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |d| {
            kept = Some(d.to_path_buf());
            probe_with(&[4, 13], |p| {
                ran(if p == 4 {
                    Candidate::Refused("no".into())
                } else {
                    Candidate::Empty
                })
            })
        },
    )
    .unwrap_err();
    assert!(format!("{e:#}").contains("held no rows"));
    let j: Value =
        serde_json::from_slice(&std::fs::read(kept.unwrap().join("probe.json")).unwrap()).unwrap();
    assert_eq!(
        j["candidates"][0],
        json!({"profile": 4, "outcome": "refused", "reason": "no", "gpu_load": "ok"})
    );
    assert_eq!(
        j["candidates"][1],
        json!({"profile": 13, "outcome": "empty", "gpu_load": "ok"})
    );
    assert!(!said.borrow().iter().any(|m| m.contains("couldn't write")));
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_probe_record_that_cannot_be_written_is_said_and_the_result_stands() {
    let dir = temp("probe-record-fails");
    let said = std::cell::RefCell::new(Vec::new());
    let got = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |d| {
            std::fs::create_dir(d.join("probe.json")).unwrap();
            probed_f32(1)
        },
    );
    assert_eq!(got.unwrap().profile, 1);
    let said = said.borrow();
    let line = said
        .iter()
        .find(|m| m.contains("couldn't write the probe's record to"));
    assert!(line.is_some(), "{said:?}");
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_candidate_empty_names_each_and_chooses_nothing() {
    let probed = probe_with(&[4, 13, 0], |_| ran(read_info(idle_p13().as_bytes()))).unwrap();
    assert_eq!(probed.empty, [4, 13, 0]);
    assert!(tpl::choose(&probed.found).is_none());
    let why = no_profile("Apple M4 Max", &probed);
    for p in [4, 13, 0] {
        assert!(
            why.contains(&format!("; profile {p}: its counter table held no rows")),
            "{why}"
        );
    }
    assert!(!why.contains("was refused"), "{why}");
}

#[test]
fn an_empty_candidate_beside_a_good_one_leaves_the_good_one_chosen() {
    let dir = temp("empty-beside-good");
    let e = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        |_| {},
        |_| {
            probe_with(&[13, 1], |p| {
                ran(if p == 13 {
                    Candidate::Empty
                } else {
                    Candidate::Counters(named(&["F32 Utilization"]))
                })
            })
        },
    );
    let chosen = e.unwrap();
    assert_eq!(chosen.profile, 1);
    assert!(cache_file(&dir).values().any(|c| c.profile == 1));
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_probe_with_only_empty_tables_refuses_names_the_folder_and_caches_nothing() {
    let dir = temp("all-empty");
    let e = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        |_| {},
        |_| probe_with(&[4, 13], |_| ran(Candidate::Empty)),
    )
    .unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.contains("held no rows") && e.contains("retained probe records: "),
        "{e}"
    );
    assert!(!e.contains("was refused"), "{e}");
    assert!(!dir.join("xctrace-profiles.json").exists());
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

fn refusal_of(export: &str) -> String {
    match read_info(export.as_bytes()) {
        Candidate::Refused(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_truncated_export_is_a_refused_candidate_with_its_reason() {
    let cut = &M1_ULTRA_INFO[..M1_ULTRA_INFO.len() / 2];
    let why = refusal_of(cut);
    assert!(why.starts_with("its counter table was refused: "), "{why}");
    assert!(why.contains("the export ends inside row"), "{why}");
}

#[test]
fn an_export_with_no_counters_is_a_refused_candidate() {
    assert_eq!(
        refusal_of("<trace-query-result></trace-query-result>"),
        "its counter table was refused: the export holds no counters"
    );
}

#[test]
fn bad_counter_metadata_is_a_refused_candidate_with_its_reason() {
    let ring = "<uint32 id=\"8\" fmt=\"8\">8</uint32>";
    assert!(M1_ULTRA_INFO.contains(ring));
    assert_eq!(
        refusal_of(&M1_ULTRA_INFO.replacen(ring, "<uint32 id=\"8\">0</uint32>", 1)),
        "its counter table was refused: counter 0 has no usable ring buffer count"
    );
    let weighted = "<boolean id=\"9\" fmt=\"Yes\">1</boolean>";
    assert!(M1_ULTRA_INFO.contains(weighted));
    assert_eq!(
        refusal_of(&M1_ULTRA_INFO.replacen(weighted, "<boolean id=\"9\">2</boolean>", 1)),
        "its counter table was refused: counter 0 has an unreadable weighted-accumulation flag"
    );
    assert_eq!(
        refusal_of("<row><a>1</a></row>"),
        "its counter table was refused: a counter info row without an id and a name"
    );
}

#[test]
fn a_saved_trace_is_used_whatever_the_log_says() {
    assert!(saved(4, true, "exit status: 0", "profile not supported").unwrap());
}

#[test]
fn a_profile_xctrace_refuses_as_not_supported_is_not_an_error() {
    assert!(!saved(
        13,
        false,
        "exit status: 2",
        "Error: profile 13 is not supported"
    )
    .unwrap());
}

#[test]
fn any_other_failed_recording_is_an_error_with_xctraces_words() {
    let e = saved(13, false, "exit status: 1", " Recording failed\n").unwrap_err();
    assert_eq!(
        e.to_string(),
        "xctrace's probe recording with profile 13 exited with exit status: 1: Recording failed"
    );
    let e = saved(0, false, "signal: 9", "").unwrap_err();
    assert_eq!(
        e.to_string(),
        "xctrace's probe recording with profile 0 exited with signal: 9: "
    );
}

const KEY_FOR_M1: (&str, Option<u32>, &str) = ("Apple M1 Ultra", Some(48), "26.6.2");
const XCTRACE: &str = "xctrace version 27.0 (27A266a)";

fn probed_f32(profile: i64) -> Result<Probed> {
    Ok(Probed {
        found: vec![(profile, named(&["F32 Utilization", "F16 Utilization"]))],
        refused: vec![(13, "xctrace says it isn't supported".into())],
        empty: Vec::new(),
        loads: vec![(profile, Load::Ok), (13, Load::Ok)],
    })
}

fn said_into(said: &std::cell::RefCell<Vec<String>>) -> impl Fn(String) + '_ {
    move |m| said.borrow_mut().push(m)
}

fn cache_file(dir: &Path) -> BTreeMap<String, tpl::Cached> {
    tpl::read_cache(
        std::fs::read_to_string(dir.join("xctrace-profiles.json"))
            .ok()
            .as_deref(),
    )
}

#[test]
fn a_first_run_probes_says_so_and_caches_the_choice() {
    let dir = temp("profile-miss");
    let said = Default::default();
    let mut scratch = None;
    let got = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |d| {
            assert!(d.is_dir());
            scratch = Some(d.to_path_buf());
            probed_f32(4)
        },
    )
    .unwrap();
    let want = tpl::Cached {
        profile: 4,
        counters: vec!["F32 Utilization".into(), "F16 Utilization".into()],
    };
    assert_eq!(got, want);
    let key = tpl::cache_key("Apple M1 Ultra", Some(48), "26.6.2", XCTRACE);
    assert_eq!(cache_file(&dir), BTreeMap::from([(key, want)]));
    assert_eq!(
        *said.borrow(),
        [format!(
            "diescope: counter profile probe: Apple M1 Ultra, {XCTRACE}"
        )]
    );
    let probe = scratch.unwrap();
    assert!(probe.is_dir());
    assert!(probe.starts_with(dir.join("xctrace-probe").join("apple_m1_ultra")));
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_run_reads_the_cache_and_does_not_probe() {
    let dir = temp("profile-hit");
    let said = Default::default();
    let first = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| probed_f32(4),
    )
    .unwrap();
    said.borrow_mut().clear();
    let second = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| panic!("probed again"),
    )
    .unwrap();
    assert_eq!(second, first);
    assert!(!said.borrow().iter().any(|m| m.contains("couldn't write")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn another_chip_macos_or_xcode_is_a_miss_and_keeps_the_first_entry() {
    let dir = temp("profile-keys");
    let said = Default::default();
    let mut probes = 0;
    let mut ask = |xctrace: &str, key: (&str, Option<u32>, &str), p: i64| {
        profile_in(Some(dir.clone()), xctrace, key, said_into(&said), |_| {
            probes += 1;
            probed_f32(p)
        })
        .unwrap()
        .profile
    };
    assert_eq!(ask(XCTRACE, KEY_FOR_M1, 4), 4);
    assert_eq!(ask(XCTRACE, ("Apple M4 Max", Some(40), "27.0.1"), 13), 13);
    assert_eq!(ask(XCTRACE, ("Apple M1 Ultra", Some(64), "26.6.2"), 0), 0);
    assert_eq!(ask("xctrace version 27.1 (27A300)", KEY_FOR_M1, 1), 1);
    assert_eq!(ask(XCTRACE, KEY_FOR_M1, 9), 4);
    assert_eq!(probes, 4);
    assert_eq!(cache_file(&dir).len(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_cache_is_refused_then_probed_again_and_replaced() {
    for (n, bad) in ["not json", "[]", "{\"k\": 4}", ""].into_iter().enumerate() {
        let dir = temp(&format!("profile-bad-{n}"));
        std::fs::write(dir.join("xctrace-profiles.json"), bad).unwrap();
        let said = Default::default();
        let got = profile_in(
            Some(dir.clone()),
            XCTRACE,
            KEY_FOR_M1,
            said_into(&said),
            |_| probed_f32(4),
        )
        .unwrap();
        assert_eq!(got.profile, 4, "{bad}");
        assert_eq!(cache_file(&dir).len(), 1, "{bad}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_cache_entry_for_the_key_is_trusted_only_whole() {
    let dir = temp("profile-wrong-shape");
    let key = tpl::cache_key("Apple M1 Ultra", Some(48), "26.6.2", XCTRACE);
    std::fs::write(
        dir.join("xctrace-profiles.json"),
        format!("{{\"{key}\": {{\"profile\": 4}}}}"),
    )
    .unwrap();
    let said = Default::default();
    let mut probed = false;
    profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| {
            probed = true;
            probed_f32(4)
        },
    )
    .unwrap();
    assert!(probed);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_no_cache_folder_it_probes_every_time_and_writes_nothing() {
    let said = Default::default();
    let mut probes = 0;
    for _ in 0..2 {
        profile_in(None, XCTRACE, KEY_FOR_M1, said_into(&said), |_| {
            probes += 1;
            probed_f32(4)
        })
        .unwrap();
    }
    assert_eq!(probes, 2);
}

#[test]
fn a_chip_with_no_usable_profile_says_what_each_candidate_gave() {
    let dir = temp("profile-none");
    let said = Default::default();
    let e = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| {
            Ok(Probed {
                found: vec![(1, named(&["F16 Utilization", "ALU Utilization"]))],
                refused: vec![
                    (4, "xctrace says it isn't supported".into()),
                    (
                        13,
                        "its counter table was refused: the export ends inside row 3".into(),
                    ),
                ],
                empty: Vec::new(),
                loads: vec![(1, Load::Ok), (4, Load::Ok), (13, Load::Ok)],
            })
        },
    )
    .unwrap_err();
    let want =
        "no counter profile on Apple M1 Ultra gives F32 Utilization (tried [4, 13, 0, 1, 2, 3]); \
         profile 1 gave 2 counters without it; profile 4: xctrace says it isn't supported; \
         profile 13: its counter table was refused: the export ends inside row 3; \
         retained probe records: ";
    let said = e.to_string();
    let folder = said.strip_prefix(want).expect(&said);
    assert!(Path::new(folder).starts_with(dir.join("xctrace-probe")));
    assert!(Path::new(folder).is_dir());
    assert!(cache_file(&dir).is_empty());
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_probe_caches_nothing_keeps_its_folder_and_leaves_no_lock() {
    let dir = temp("profile-fail");
    let said = Default::default();
    let mut scratch = None;
    let e = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |d| {
            scratch = Some(d.to_path_buf());
            bail!("xctrace's 1 s probe recording took over 120 s and was stopped")
        },
    )
    .unwrap_err();
    let scratch = scratch.unwrap();
    assert_eq!(
        format!("{e:#}"),
        format!(
            "the probe's records are in {}: xctrace's 1 s probe recording took over 120 s \
             and was stopped",
            scratch.display()
        )
    );
    assert!(!dir.join("xctrace-profiles.json").exists());
    assert!(scratch.is_dir());
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cache_that_cannot_be_saved_is_said_and_the_choice_still_returns() {
    let dir = temp("profile-nosave");
    std::fs::create_dir(dir.join("xctrace-profiles.json")).unwrap();
    let said = Default::default();
    let got = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| probed_f32(4),
    )
    .unwrap();
    assert_eq!(got.profile, 4);
    let said = said.borrow();
    assert_eq!(said.len(), 2);
    let want = format!(
        "diescope: couldn't save the counter profile to {}: ",
        dir.join("xctrace-profiles.json").display()
    );
    assert!(said[1].starts_with(&want), "{}", said[1]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cache_folder_that_cannot_be_made_is_an_error_before_any_probe() {
    let dir = temp("profile-nofolder");
    let blocker = dir.join("file");
    std::fs::write(&blocker, "x").unwrap();
    let said = Default::default();
    let e = profile_in(
        Some(blocker.join("diescope")),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| panic!("probed"),
    )
    .unwrap_err();
    assert!(e.downcast_ref::<std::io::Error>().is_some(), "{e:#}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_run_that_waited_on_the_lock_uses_what_the_other_run_saved() {
    let dir = temp("profile-waited");
    let lock = taken(&dir.join("xctrace-profiles.lock"), Duration::from_secs(60));
    let key = tpl::cache_key("Apple M1 Ultra", Some(48), "26.6.2", XCTRACE);
    let saved_dir = dir.clone();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        let c = BTreeMap::from([(
            key,
            tpl::Cached {
                profile: 4,
                counters: vec!["F32 Utilization".into()],
            },
        )]);
        std::fs::write(
            saved_dir.join("xctrace-profiles.json"),
            tpl::write_cache(&c).unwrap(),
        )
        .unwrap();
        drop(lock);
    });
    let said = Default::default();
    let got = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        said_into(&said),
        |_| panic!("probed after the other run saved"),
    )
    .unwrap();
    other.join().unwrap();
    assert_eq!(got.profile, 4);
    assert!(!said.borrow().iter().any(|m| m.contains("couldn't write")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_probe_of_this_mac_chooses_a_profile() {
    if !live() {
        return;
    }
    let _recording = crate::fixtures::recording();
    let x = xcode().unwrap();
    let dir = scratch_dir().unwrap();
    let probed = probe_with(&tpl::CANDIDATES, |p| candidate(&x, &dir, p, system_load)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    for (p, cs) in &probed.found {
        println!("profile {p}: {} counters", cs.len());
    }
    for (p, why) in &probed.refused {
        println!("profile {p}: {why}");
    }
    let chosen = tpl::choose(&probed.found);
    println!("{}: chosen {chosen:?}", x.xctrace);
    assert!(chosen.is_some());
}

#[test]
fn probe_folders_in_one_second_never_reuse_each_other() {
    let cache = temp("probe-folders");
    let a = probe_dir_at(&cache, "Apple M1 Ultra", 1_000).unwrap();
    std::fs::write(a.join("p4.log"), "first").unwrap();
    let b = probe_dir_at(&cache, "Apple M1 Ultra", 1_000).unwrap();
    let c = probe_dir_at(&cache, "Apple M1 Ultra", 1_000).unwrap();
    assert_eq!(a.file_name().unwrap(), "1000");
    assert_eq!(b.file_name().unwrap(), "1000-1");
    assert_eq!(c.file_name().unwrap(), "1000-2");
    assert_eq!(std::fs::read_to_string(a.join("p4.log")).unwrap(), "first");
    assert!(std::fs::read_dir(&b).unwrap().next().is_none());
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_probe_folder_that_cannot_be_made_is_named() {
    let cache = temp("probe-blocked");
    std::fs::write(cache.join("xctrace-probe"), "in the way").unwrap();
    let e = probe_dir_at(&cache, "Apple M1 Ultra", 1).unwrap_err();
    assert!(
        e.to_string().starts_with("couldn't make the probe folder "),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn leftover_capture_folders_are_named_in_one_note() {
    let root = temp("sweep-note");
    let held = root.join("diescope-xctrace-1001-5");
    std::fs::create_dir_all(&held).unwrap();
    std::fs::write(held.join(KEEP_MARK), "").unwrap();
    std::fs::write(held.join("record.log"), "xctrace's words").unwrap();
    assert_eq!(sweep(&root, 1, |_| false), std::slice::from_ref(&held));
    assert!(held.join("record.log").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_kept_capture_moves_to_its_folder_without_its_mark() {
    let root = temp("keep-move");
    let scratch = root.join("scratch");
    std::fs::create_dir_all(scratch.join("capture.trace")).unwrap();
    std::fs::write(scratch.join("capture.trace").join("store"), "t").unwrap();
    std::fs::write(scratch.join("record.log"), "log").unwrap();
    std::fs::write(scratch.join(KEEP_MARK), "").unwrap();
    let dir = root.join("kept");
    keep_scratch(&scratch, &dir).unwrap();
    assert!(!scratch.exists());
    assert!(dir.join("capture.trace").join("store").exists());
    assert!(dir.join("record.log").exists());
    assert!(!dir.join(KEEP_MARK).exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_kept_capture_that_cannot_move_stays_where_it_is() {
    let root = temp("keep-nomove");
    let scratch = root.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("record.log"), "log").unwrap();
    let dir = root.join("full");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("other"), "x").unwrap();
    let e = keep_scratch(&scratch, &dir).unwrap_err();
    assert!(format!("{e:#}").contains("isn't empty"));
    assert!(scratch.join("record.log").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_second_capture_kept_to_the_same_folder_leaves_the_first_intact() {
    let root = temp("keep-twice");
    let dir = root.join("kept");
    let make = |name: &str, text: &str| {
        let scratch = root.join(name);
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("record.log"), text).unwrap();
        std::fs::write(scratch.join(KEEP_MARK), "").unwrap();
        scratch
    };
    let (first, second) = (make("one", "first"), make("two", "second"));
    keep_scratch(&first, &dir).unwrap();
    let e = keep_scratch(&second, &dir).unwrap_err();
    assert!(format!("{e:#}").contains("isn't empty"), "{e:#}");
    assert_eq!(
        std::fs::read_to_string(dir.join("record.log")).unwrap(),
        "first"
    );
    assert!(second.join("record.log").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_folder_being_kept_to_is_claimed_and_left_alone() {
    let root = temp("keep-claim");
    let (scratch, dir) = (root.join("scratch"), root.join("kept"));
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("record.log"), "log").unwrap();
    std::fs::write(claim_path(&dir), "").unwrap();
    let e = keep_scratch(&scratch, &dir).unwrap_err();
    assert!(format!("{e:#}").contains("another capture is being kept there"));
    assert!(scratch.join("record.log").exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_copy_never_replaces_a_file_that_is_already_there() {
    let root = temp("copy-keeps");
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(from.join("record.log"), "new").unwrap();
    std::fs::write(to.join("record.log"), "old").unwrap();
    assert!(copy_tree(&from, &to).is_err());
    assert_eq!(
        std::fs::read_to_string(to.join("record.log")).unwrap(),
        "old"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_probe_block_names_each_candidate_and_the_warnings_xctrace_logged() {
    let dir = temp("probe-json");
    std::fs::write(
        dir.join("p13.log"),
        "Starting recording\n[Warning] GPU Service reported error: not supported\nSaved\n",
    )
    .unwrap();
    let probed = Probed {
        found: vec![(1, named(&["F16 Utilization", "ALU Utilization"]))],
        refused: vec![(13, "xctrace says it isn't supported".into())],
        empty: vec![4],
        loads: vec![(1, Load::Ok), (13, Load::NotStarted), (4, Load::Failed(1))],
    };
    let j = probe_json(&dir, &probed);
    assert_eq!(j["from_cache"], false);
    assert_eq!(j["folder"], dir.display().to_string());
    assert_eq!(
        j["candidates"],
        json!([
            {"profile": 1, "outcome": "counters", "counters": 2, "gpu_load": "ok"},
            {"profile": 13, "outcome": "refused", "reason": "xctrace says it isn't supported",
             "gpu_load": "not started"},
            {"profile": 4, "outcome": "empty", "gpu_load": "no Metal device"},
        ])
    );
    assert_eq!(
        j["warnings"],
        json!([{"profile": 13, "lines": ["[Warning] GPU Service reported error: not supported"]}])
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn ran(got: Candidate) -> Result<(Candidate, Load)> {
    Ok((got, Load::Ok))
}

/// The probe of profile 13 through `candidate_with`, with a load that ends with `code`
/// (`None`: not started), a recording command `sh_cmd` and the counter table `info`.
fn probe_real(
    name: &str,
    code: Option<i32>,
    sh_cmd: &str,
    info: String,
) -> (Result<tpl::Cached>, PathBuf, Arc<AtomicBool>) {
    let dir = temp(name);
    let joined = Arc::new(AtomicBool::new(false));
    let seen = joined.clone();
    let sh_cmd = sh_cmd.to_string();
    let got = profile_in(
        Some(dir.clone()),
        XCTRACE,
        KEY_FOR_M1,
        |_| {},
        |d| {
            probe_with(&[13], |p| {
                let seen = seen.clone();
                let start = move || {
                    code.and_then(|c| {
                        spawn_load(BOUND, move |_| {
                            seen.store(true, Ordering::SeqCst);
                            c
                        })
                    })
                };
                let rec = |trace: &Path| {
                    let mut cmd = Command::new("sh");
                    cmd.args(["-c", &sh_cmd, "sh"]).arg(trace);
                    cmd
                };
                let table = |_: &Path, to: &Path| Ok(std::fs::write(to, &info)?);
                candidate_with(d, p, start, rec, table)
            })
        },
    );
    (got, dir, joined)
}

const SAVES: &str = "mkdir \"${1}\"; echo saved";

fn done(dir: &Path) {
    drop(taken(&dir.join("xctrace-profiles.lock"), SOON));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_load_that_ran_and_a_full_table_choose_the_profile_and_write_the_cache() {
    let (got, dir, joined) = probe_real("load-ok", Some(0), SAVES, M1_ULTRA_INFO.into());
    assert_eq!(got.unwrap().profile, 13);
    assert!(joined.load(Ordering::SeqCst));
    let key = tpl::cache_key("Apple M1 Ultra", Some(48), "26.6.2", XCTRACE);
    assert_eq!(cache_file(&dir)[&key].profile, 13);
    let record = std::fs::read_dir(dir.join("xctrace-probe/apple_m1_ultra"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("probe.json");
    let j: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(j["candidates"][0]["gpu_load"], "ok");
    done(&dir);
}

#[test]
fn a_failed_load_beside_a_good_candidate_chooses_and_does_not_refuse() {
    let (got, dir, _) = probe_real("load-bad-good", Some(2), SAVES, M1_ULTRA_INFO.into());
    assert_eq!(got.unwrap().profile, 13);
    done(&dir);
}

#[test]
fn a_failed_load_and_an_empty_table_add_the_clause_and_the_code_s_meaning() {
    for (code, why) in [
        (1, "no Metal device"),
        (2, "kernel compilation or lookup failed"),
        (3, "pipeline, buffer or command queue creation failed"),
        (4, "Metal raised an exception"),
        (5, "command buffer or encoder creation failed"),
        (6, "the GPU reported an error"),
        (9, "the load ended without a result"),
    ] {
        let (got, dir, joined) = probe_real("load-bad-empty", Some(code), SAVES, idle_p13());
        let said = format!("{:#}", got.unwrap_err());
        let clause = format!(
            "; the probe's own GPU load failed ({why}), so the table may be empty for that reason"
        );
        assert!(said.contains(&clause), "{said}");
        assert!(
            said.contains("start the GPU work first and run again"),
            "{said}"
        );
        assert!(joined.load(Ordering::SeqCst));
        assert!(cache_file(&dir).is_empty());
        done(&dir);
    }
}

#[test]
fn a_load_not_started_or_ok_beside_an_empty_table_adds_no_clause() {
    for code in [None, Some(0)] {
        let (got, dir, _) = probe_real("load-empty", code, SAVES, idle_p13());
        let said = format!("{:#}", got.unwrap_err());
        assert!(said.contains("held no rows"), "{said}");
        assert!(!said.contains("GPU load failed"), "{said}");
        done(&dir);
    }
}

#[test]
fn a_failed_recording_fails_the_probe_after_the_load_is_joined() {
    let (got, dir, joined) = probe_real("rec-fails", Some(0), "echo boom; exit 1", idle_p13());
    let said = format!("{:#}", got.unwrap_err());
    assert!(said.contains("exited with"), "{said}");
    assert!(joined.load(Ordering::SeqCst));
    done(&dir);
}

#[test]
fn the_probe_record_carries_the_load_key_for_every_candidate() {
    let probed = Probed {
        found: vec![(1, named(&["F32 Utilization"]))],
        refused: vec![(4, "no".into())],
        empty: vec![13],
        loads: vec![(1, Load::Ok), (4, Load::NotStarted), (13, Load::Failed(1))],
    };
    let j = probe_json(Path::new("none"), &probed);
    let loads: Vec<_> = j["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["gpu_load"].clone())
        .collect();
    assert_eq!(loads, ["ok", "not started", "no Metal device"]);
}

const BOUND: Duration = Duration::from_secs(5);

#[test]
fn a_load_thread_gives_its_code_and_a_panic_is_a_failure() {
    assert_eq!(join_load(spawn_load(BOUND, |_| 0)), Load::Ok);
    assert_eq!(join_load(spawn_load(BOUND, |_| 3)), Load::Failed(3));
    assert_eq!(
        join_load(spawn_load(BOUND, |_| panic!("no"))),
        Load::Failed(-1)
    );
    assert_eq!(join_load(None), Load::NotStarted);
}

#[test]
fn a_load_that_never_returns_is_given_up_on_after_its_bound() {
    let stuck = spawn_load(Duration::from_millis(100), |_| {
        std::thread::sleep(Duration::from_secs(3));
        0
    });
    let started = Instant::now();
    assert_eq!(join_load(stuck), Load::Stuck);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(Load::Stuck.why(), "the load did not stop in time");
}

/// A load that runs until stopped, and how long it ran.
fn timed_load(ran: Arc<Mutex<Option<Duration>>>) -> impl FnOnce() -> Option<Running> {
    move || {
        spawn_load(BOUND, move |stop| {
            let t0 = Instant::now();
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            *ran.lock().unwrap() = Some(t0.elapsed());
            0
        })
    }
}

fn sh(script: &'static str) -> impl FnOnce(&Path) -> Command {
    move |trace: &Path| {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script, "sh"]).arg(trace);
        cmd
    }
}

#[test]
fn the_load_runs_through_a_recorder_that_is_slow_to_be_ready() {
    let dir = temp("slow-recorder");
    let ran: Arc<Mutex<Option<Duration>>> = Arc::default();
    let slow = "sleep 0.4; mkdir \"${1}\"; echo saved";
    let table = |_: &Path, to: &Path| Ok(std::fs::write(to, M1_ULTRA_INFO)?);
    let (got, load) = candidate_with(&dir, 13, timed_load(ran.clone()), sh(slow), table).unwrap();
    assert!(matches!(got, Candidate::Counters(_)));
    assert_eq!(load, Load::Ok);
    let ran = ran.lock().unwrap().unwrap();
    assert!(ran >= Duration::from_millis(400), "{ran:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_recording_still_stops_and_joins_the_load() {
    let dir = temp("failed-recorder");
    let ran: Arc<Mutex<Option<Duration>>> = Arc::default();
    let table = |_: &Path, _: &Path| Ok(());
    let e = candidate_with(
        &dir,
        13,
        timed_load(ran.clone()),
        sh("echo boom; exit 1"),
        table,
    );
    assert!(format!("{:#}", e.unwrap_err()).contains("boom"));
    assert!(ran.lock().unwrap().is_some(), "the load was never stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_export_that_writes_no_table_fails_naming_the_file_and_caches_nothing() {
    let (dir, got) = {
        let dir = temp("no-table");
        let got = profile_in(
            Some(dir.clone()),
            XCTRACE,
            KEY_FOR_M1,
            |_| {},
            |d| {
                probe_with(&[13], |p| {
                    let table = |_: &Path, _: &Path| Ok(());
                    candidate_with(d, p, || None, sh(SAVES), table)
                })
            },
        );
        (dir, got)
    };
    let e = format!("{:#}", got.unwrap_err());
    assert!(e.contains("profile 13 wrote no counter table"), "{e}");
    assert!(e.contains("p13.xml"), "{e}");
    assert!(!dir.join("xctrace-profiles.json").exists());
    done(&dir);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn off_a_mac_the_system_load_is_not_started() {
    assert_eq!(join_load(system_load()), Load::NotStarted);
}

mod build_script {
    #![allow(dead_code)]
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/build.rs"));

    #[test]
    fn clang_gets_the_targets_architecture_and_deployment_target() {
        let args =
            |arch: &str| probe_load_args(arch, "11.0", Path::new("a.m"), Path::new("b.o")).unwrap();
        let arm = args("aarch64");
        let at = arm.iter().position(|a| a == "-target").unwrap();
        assert_eq!(arm[at + 1], "arm64-apple-macos11.0");
        assert_eq!(&arm[arm.len() - 2..], ["b.o", "a.m"]);
        assert!(args("x86_64").contains(&"x86_64-apple-macos11.0".to_string()));
    }

    #[test]
    fn an_architecture_with_no_macos_build_is_refused_naming_it() {
        let e = probe_load_args("riscv64", "11.0", Path::new("a.m"), Path::new("b.o"));
        assert_eq!(e.unwrap_err(), "no macOS build of probe_load.m for riscv64");
    }

    #[test]
    fn the_deployment_target_is_the_environments_else_the_archs_default() {
        assert_eq!(deployment_target(Some("13.3".into()), "aarch64"), "13.3");
        assert_eq!(deployment_target(Some(String::new()), "aarch64"), "11.0");
        assert_eq!(deployment_target(None, "x86_64"), "10.12");
    }
}
