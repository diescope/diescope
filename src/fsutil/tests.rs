use super::*;

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-fsutil-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn replaces_the_file_and_leaves_no_temp() {
    let dir = scratch("replace");
    let path = dir.join("out.csv");
    write_atomic(&path, "old").unwrap();
    write_atomic(&path, b"new").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    assert_eq!(names(&dir), ["out.csv"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn an_unwritable_folder_leaves_the_old_file_and_no_temp() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("readonly");
    let path = dir.join("out");
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores the mode, so a write that works anyway means this can't be tested here.
    let probe = dir.join("probe");
    let root = std::fs::write(&probe, "").is_ok();
    let result = write_atomic(&path, "new");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !root {
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(names(&dir), ["out"]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Someone else's file stays as it was when a link to it waits at the temporary path.
#[cfg(unix)]
#[test]
fn a_link_at_the_temporary_path_is_not_written_through() {
    let dir = scratch("tmp-link");
    let theirs = dir.join("theirs");
    std::fs::write(&theirs, "keep").unwrap();
    let tmp = format!("page.html.{}.tmp", std::process::id());
    std::os::unix::fs::symlink(&theirs, dir.join(tmp)).unwrap();
    write_atomic(&dir.join("page.html"), "page").unwrap();
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "keep");
    assert_eq!(
        std::fs::read_to_string(dir.join("page.html")).unwrap(),
        "page"
    );
    assert_eq!(names(&dir), ["page.html", "theirs"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
