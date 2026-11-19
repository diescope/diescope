//! Ctrl-C, SIGTERM, and SIGHUP while a command runs. The first is passed on to the command
//! and the run finishes normally once it exits; a second stops waiting.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

pub(crate) const SIGTERM: i32 = libc::SIGTERM;
pub(crate) const SIGKILL: i32 = libc::SIGKILL;

static LAST: AtomicI32 = AtomicI32::new(0);
static COUNT: AtomicU32 = AtomicU32::new(0);

extern "C" fn on_signal(sig: i32) {
    LAST.store(sig, Ordering::SeqCst);
    COUNT.fetch_add(1, Ordering::SeqCst);
}

/// Catches SIGHUP, SIGINT, and SIGTERM. One that can't be caught keeps its default, which
/// ends diescope without a report, so a warning says so and the run goes on.
pub(crate) fn install() {
    for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        let handler: extern "C" fn(i32) = on_signal;
        // SAFETY: `signal` is called with a valid signal number and a handler that lives
        // for the whole program. The handler only stores to lock-free atomics, which is
        // safe inside a signal handler.
        let previous = unsafe { libc::signal(sig, handler as libc::sighandler_t) };
        if previous == libc::SIG_ERR {
            eprintln!(
                "diescope: warning: could not catch signal {sig} ({}); it will stop diescope without a report",
                std::io::Error::last_os_error()
            );
        }
    }
}

/// The last signal received, and how many have arrived.
pub(crate) fn received() -> (i32, u32) {
    (LAST.load(Ordering::SeqCst), COUNT.load(Ordering::SeqCst))
}

/// Sends `sig` to the command, whatever it is. Whether it's done: the command having
/// already ended counts as done; any other failure is said, and it can be tried again.
pub(crate) fn send(pid: u32, sig: i32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return true;
    };
    // SAFETY: `kill` only sends a signal to the process this run spawned; it reads or
    // writes no memory of ours.
    if unsafe { libc::kill(pid, sig) } == 0 {
        return true;
    }
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::ESRCH) {
        return true;
    }
    eprintln!("diescope: could not send signal {sig} to the command ({e}); will try again");
    false
}

/// Passes `sig` on to the command. Not SIGINT: Ctrl-C in a terminal already reaches the
/// command, which shares diescope's process group, and a second SIGINT makes many programs
/// quit in the middle of their cleanup. So a SIGINT sent to diescope alone, with `kill`,
/// isn't passed on. If sending fails, diescope says so and keeps waiting.
pub(crate) fn forward(pid: u32, sig: i32) {
    if sig == libc::SIGINT {
        return;
    }
    let Ok(pid) = i32::try_from(pid) else {
        return;
    };
    // SAFETY: as in `send`.
    if unsafe { libc::kill(pid, sig) } != 0 {
        eprintln!(
            "diescope: could not pass signal {sig} to the command ({}); still waiting for it",
            std::io::Error::last_os_error()
        );
    }
}
