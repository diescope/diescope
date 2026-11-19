//! File helpers shared across commands.

use std::io::Write as _;
use std::path::Path;

/// Writes `bytes` to `path` through a temporary file beside it and a rename, so a reader
/// never sees half a file. The temporary file is removed when a step fails, leaving the old
/// file as it was. The data isn't synced to disk: that takes a few hundred milliseconds on
/// a busy machine and seconds on a loaded one, and a file lost to a crash is not worth that
/// wait at the end of every run.
pub(crate) fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    // Named for the process, so two writing the same path don't share one.
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = Path::new(&tmp);
    // A link left at the temporary path is removed, not written through: `create_new`
    // refuses anything that's there.
    let _ = std::fs::remove_file(tmp);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .and_then(|mut f| f.write_all(bytes.as_ref()))
        .and_then(|()| std::fs::rename(tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    written
}

#[cfg(test)]
mod tests;
