use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    out.status.success().then_some(text)
}

fn owns(root: &Path) -> bool {
    let top = git(root, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    matches!((top.and_then(|t| t.canonicalize().ok()), root.canonicalize()), (Some(a), Ok(b)) if a == b)
}

fn commit(root: &Path) -> Option<String> {
    if owns(root) {
        let head = git(root, &["rev-parse", "HEAD"]);
        let dirty = git(root, &["status", "--porcelain", "--", "."]);
        if let (Some(head), Some(dirty)) = (head, dirty) {
            return Some(if dirty.is_empty() {
                head
            } else {
                format!("{head}-dirty")
            });
        }
    }
    match std::env::var("DIESCOPE_COMMIT") {
        Ok(c) if !c.trim().is_empty() => Some(c.trim().to_string()),
        _ => None,
    }
}

fn watch_git(root: &Path) {
    let path = |args: &[&str]| git(root, args).map(PathBuf::from);
    let Some(dir) = path(&["rev-parse", "--absolute-git-dir"]) else {
        return;
    };
    let common = path(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .unwrap_or_else(|| dir.clone());
    println!("cargo:rerun-if-changed={}", dir.join("HEAD").display());
    println!("cargo:rerun-if-changed={}", dir.join("index").display());
    println!(
        "cargo:rerun-if-changed={}",
        common.join("packed-refs").display()
    );
    if let Some(r) = git(root, &["symbolic-ref", "-q", "HEAD"]) {
        println!("cargo:rerun-if-changed={}", common.join(r).display());
    }
}

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    for p in ["src", "tests", "Cargo.toml", "build.rs"] {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
    println!("cargo:rerun-if-env-changed=DIESCOPE_COMMIT");
    watch_git(&root);
    if let Some(commit) = commit(&root) {
        println!("cargo:rustc-env=DIESCOPE_COMMIT={commit}");
    }
}
