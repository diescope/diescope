use super::*;
use crate::parse_args;

fn parse(args: &[&str]) -> Result<Options> {
    parse_args::<Options>(args)
}

#[test]
fn the_defaults_measure_gpu_zero_every_10_ms() {
    let o = parse(&["sleep", "5"]).unwrap();
    assert_eq!((o.device, o.interval_ms), (0, 10));
    assert!(o.report.is_none());
    assert_eq!(o.command, ["sleep", "5"]);
    o.validate().unwrap();
}

#[test]
fn every_flag_before_the_command_is_read() {
    let o = parse(&[
        "--device",
        "2",
        "--interval-ms",
        "5",
        "--report",
        "out",
        "--",
        "python",
        "t.py",
    ])
    .unwrap();
    assert_eq!((o.device, o.interval_ms), (2, 5));
    assert_eq!(o.report.as_deref(), Some(std::path::Path::new("out")));
    assert_eq!(o.command, ["python", "t.py"]);
    // A repeated flag's last value wins.
    assert_eq!(
        parse(&["--device", "1", "--device", "3", "x"])
            .unwrap()
            .device,
        3
    );
}

/// The first word that isn't a flag starts the command, and the rest is its own, flags and
/// all; `--` starts it too, for a name that begins with a dash.
#[test]
fn the_command_starts_at_the_first_word_or_after_dashes() {
    let e = parse(&["--bad-flag"]).err().unwrap().to_string();
    assert!(
        e.starts_with("unexpected argument '--bad-flag' found"),
        "{e}"
    );
    let e = parse(&["--interval-ms", "5", "-x", "true"]).err().unwrap();
    assert!(
        e.to_string().starts_with("unexpected argument '-x' found"),
        "{e}"
    );
    // A lone dash is a word, as in most tools, so it names the command.
    assert_eq!(parse(&["-"]).unwrap().command, ["-"]);
    assert_eq!(
        parse(&["--", "-weird-name"]).unwrap().command,
        ["-weird-name"]
    );
    assert_eq!(parse(&["ls", "--bad"]).unwrap().command, ["ls", "--bad"]);
    assert_eq!(
        parse(&["--device", "1", "ls", "--device", "9"])
            .unwrap()
            .command,
        ["ls", "--device", "9"]
    );
}

#[test]
fn a_run_needs_a_command_and_an_interval() {
    let e = parse(&[]).unwrap().validate().unwrap_err().to_string();
    assert!(
        e.starts_with("no command given\n\nUsage: diescope run [options] -- <command>"),
        "{e}"
    );
    let e = parse(&["--interval-ms", "0", "x"])
        .unwrap()
        .validate()
        .unwrap_err();
    assert_eq!(e.to_string(), "--interval-ms needs at least 1, got 0");
    // Past 10 ms the sample each drain drops is more than 1% of the run.
    for long in ["11", "1000", &u64::MAX.to_string()] {
        let e = parse(&["--interval-ms", long, "x"])
            .unwrap()
            .validate()
            .unwrap_err();
        assert!(
            e.to_string()
                .starts_with(&format!("--interval-ms can be at most 10, got {long}. ")),
            "{e}"
        );
    }
    for ok in ["1", "10"] {
        parse(&["--interval-ms", ok, "x"])
            .unwrap()
            .validate()
            .unwrap();
    }
    assert!(parse(&["--interval-ms", "-3", "x"]).is_err());
    assert!(parse(&["--device", "one", "x"]).is_err());
}

#[test]
fn how_the_command_ended_becomes_an_exit_code() {
    assert_eq!(Exit::Code(0).code(), 0);
    assert_eq!(Exit::Code(7).code(), 7);
    assert_eq!(Exit::Signal(15).code(), 143);
    assert_eq!(Exit::Code(7).describe(), "exited with code 7");
    assert_eq!(Exit::Signal(9).describe(), "was killed by signal 9");
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        exit_of(std::process::ExitStatus::from_raw(3 << 8)),
        Exit::Code(3)
    );
    assert_eq!(
        exit_of(std::process::ExitStatus::from_raw(9)),
        Exit::Signal(9)
    );
}

/// A dead sampler leaves what it sent, with its note; any other counter error ends the
/// measurement.
#[test]
fn a_dead_sampler_is_a_note_and_other_errors_fail() {
    let died: anyhow::Error = collect::SamplerDied("the sampler died".into()).into();
    assert_eq!(
        ChipStop::from(died),
        ChipStop::Died("the sampler died".into())
    );
    let other = anyhow::anyhow!("decode failed").context("draining");
    assert_eq!(
        ChipStop::from(other),
        ChipStop::Failed("draining: decode failed".into())
    );
}
