//! Diescope: the command line. clap parses it, and prints each command's help from the
//! `USAGE` its module writes by hand, in place of help it would generate.

// The NVIDIA-only modules have no caller on a Mac.
#![cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]

// These four shadow std's print macros for every module below. Rust ignores SIGPIPE, so with
// `diescope ... | head` (or `2>&1 | head`) std's versions panic once the reader has gone
// and the command exits 101, perhaps before it wrote its report. A reader that closed the
// pipe wants no more output, so `emit` drops that one error (BrokenPipe) and the command
// carries on. Any other write error panics as std's do, so nothing is lost silently.
// Tests keep std's versions, whose output the test harness captures.
#[cfg(not(test))]
macro_rules! println {
    () => { crate::emit(&mut std::io::stdout().lock(), "stdout", format_args!(""), true) };
    ($($arg:tt)*) => { crate::emit(&mut std::io::stdout().lock(), "stdout", format_args!($($arg)*), true) };
}
#[cfg(not(test))]
macro_rules! print {
    ($($arg:tt)*) => { crate::emit(&mut std::io::stdout().lock(), "stdout", format_args!($($arg)*), false) };
}
#[cfg(not(test))]
macro_rules! eprintln {
    () => { crate::emit(&mut std::io::stderr().lock(), "stderr", format_args!(""), true) };
    ($($arg:tt)*) => { crate::emit(&mut std::io::stderr().lock(), "stderr", format_args!($($arg)*), true) };
}
#[cfg(not(test))]
macro_rules! eprint {
    ($($arg:tt)*) => { crate::emit(&mut std::io::stderr().lock(), "stderr", format_args!($($arg)*), false) };
}

/// Writes `args` (and a newline) to `out` for the macros above. The callers pass a locked
/// stream, so a line is written whole, as std's `println!` does, even with another thread printing. A closed pipe is ignored;
/// any other error panics like std's `println!`, naming the stream.
#[cfg_attr(test, allow(dead_code))]
fn emit(out: &mut dyn std::io::Write, stream: &str, args: std::fmt::Arguments, newline: bool) {
    let mut result = out.write_fmt(args);
    if result.is_ok() && newline {
        result = out.write_all(b"\n");
    }
    if let Err(e) = result {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            panic!("failed printing to {stream}: {e}");
        }
    }
}

mod calibrate;
mod collect;
mod dieutil;
mod env;
#[cfg(test)]
mod fixtures;
mod fsutil;
mod metrics;
mod run;
mod setup;
mod time;
mod view;

use anyhow::Result;
use std::process::ExitCode;

/// The version this binary reports.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The commit this binary was built from: 40 hex or `<40 hex>-dirty`; none when it was
/// built outside git without `DIESCOPE_COMMIT`.
const COMMIT: Option<&str> = option_env!("DIESCOPE_COMMIT");

const USAGE: &str = "\
Usage: diescope <command>

Commands:
  run        Measure one command: GPU-Util next to DIE-Util
  calibrate  Check the chip counters against work Diescope counts itself
  view       Write one HTML page of report folders, with each run's numbers and chart
  setup      Check what this machine's GPUs need for Diescope to read their counters

diescope <command> --help shows the options. diescope --version shows the version.";

#[derive(clap::Parser)]
#[command(
    name = "diescope",
    version,
    override_help = USAGE,
    override_usage = "diescope <command>"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(clap::Subcommand)]
enum Cmd {
    // Boxed: run's flags make it several times the size of the other variants.
    #[command(
        about = run::ABOUT,
        after_help = run::AFTER_HELP,
        override_usage = "diescope run [options] -- <command> [args...]"
    )]
    Run(Box<run::Options>),
    #[command(override_help = calibrate::USAGE)]
    Calibrate(calibrate::Options),
    #[command(override_help = view::USAGE)]
    View(view::Options),
    #[command(override_help = setup::USAGE)]
    Setup,
}

/// clap's error as ours: `main` adds the "diescope: " prefix that replaces clap's "error: ".
fn usage_error(e: &clap::Error) -> anyhow::Error {
    let text = e.render().to_string();
    anyhow::anyhow!("{}", text.trim_start_matches("error: ").trim_end())
}

/// Parses under the rule every command shares: a repeated flag's last value wins, so a
/// script can override a flag it already passed.
fn parse<P: clap::Parser>(args: impl IntoIterator<Item = String>) -> Result<P, clap::Error> {
    fn house_rules(c: clap::Command) -> clap::Command {
        c.args_override_self(true).mut_subcommands(house_rules)
    }
    let matches = house_rules(P::command()).try_get_matches_from(args)?;
    P::from_arg_matches(&matches)
}

/// One command's flags from `args`, for that command's unit tests.
#[cfg(test)]
fn parse_args<T: clap::Args>(args: &[&str]) -> Result<T> {
    #[derive(clap::Parser)]
    struct Only<T: clap::Args> {
        #[command(flatten)]
        args: T,
    }
    let argv = std::iter::once("diescope").chain(args.iter().copied());
    parse::<Only<T>>(argv.map(String::from))
        .map(|o| o.args)
        .map_err(|e| usage_error(&e))
}

fn dispatch(args: Vec<String>) -> Result<ExitCode> {
    let cli = match parse::<Cli>(args) {
        Ok(cli) => cli,
        // Printed by `print!`, not clap, so a closed pipe stays quiet.
        Err(e)
            if matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            print!("{}", e.render());
            return Ok(ExitCode::SUCCESS);
        }
        Err(e) => return Err(usage_error(&e)),
    };
    match cli.command {
        Some(Cmd::Run(o)) => run::run(*o),
        Some(Cmd::Calibrate(o)) => calibrate::run(o),
        Some(Cmd::View(o)) => view::command(&o),
        Some(Cmd::Setup) => setup::command(),
        // Like a mistyped command: usage on stderr, exit 2.
        None => Err(anyhow::anyhow!("no command given\n\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let result = match args.get(1).map(String::as_str) {
        // The chip counters' child process, started by run: a pipe protocol
        // between two diescopes, outside the command line people type.
        #[cfg(target_os = "linux")]
        Some("sampler") => collect::sampler::serve(args.into_iter().skip(2)),
        _ => dispatch(args),
    };
    result.unwrap_or_else(|e| {
        eprintln!("diescope: {e:#}");
        ExitCode::from(2)
    })
}
