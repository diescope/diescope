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

/// The clang arguments that compile `src` to `obj` for a macOS target of Cargo's `arch`
/// and the deployment target `min`.
fn probe_load_args(arch: &str, min: &str, src: &Path, obj: &Path) -> Result<Vec<String>, String> {
    let arch = match arch {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => return Err(format!("no macOS build of probe_load.m for {other}")),
    };
    let target = format!("{arch}-apple-macos{min}");
    let (obj, src) = (obj.display().to_string(), src.display().to_string());
    let args = ["clang", "-target", &target, "-fobjc-arc", "-O2", "-c", "-o"];
    Ok(args
        .iter()
        .map(ToString::to_string)
        .chain([obj, src])
        .collect())
}

/// The macOS deployment target: the environment's, else rustc's own default for `arch`.
fn deployment_target(env: Option<String>, arch: &str) -> String {
    env.filter(|v| !v.is_empty())
        .unwrap_or_else(|| if arch == "aarch64" { "11.0" } else { "10.12" }.to_string())
}

fn probe_load(root: &Path) {
    let target = |k: &str| std::env::var(k).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "macos" {
        return;
    }
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let arch = target("CARGO_CFG_TARGET_ARCH");
    let min = deployment_target(std::env::var("MACOSX_DEPLOYMENT_TARGET").ok(), &arch);
    let src = root.join("src/collect/apple/probe_load.m");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let obj = out.join("probe_load.o");
    let args = probe_load_args(&arch, &min, &src, &obj).unwrap_or_else(|e| panic!("{e}"));
    let built = Command::new("xcrun").args(&args).status();
    assert!(
        built.is_ok_and(|s| s.success()),
        "xcrun clang couldn't compile {}",
        src.display()
    );
    let lib = out.join("libprobe_load.a");
    let archived = Command::new("ar").arg("crs").arg(&lib).arg(&obj).status();
    assert!(
        archived.is_ok_and(|s| s.success()),
        "ar couldn't archive {}",
        obj.display()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=probe_load");
    println!("cargo:rustc-link-lib=framework=Metal");
    println!("cargo:rustc-link-lib=framework=Foundation");
}

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    for p in ["src", "tests", "Cargo.toml", "build.rs"] {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
    println!("cargo:rerun-if-env-changed=DIESCOPE_COMMIT");
    watch_git(&root);
    probe_load(&root);
    if let Some(commit) = commit(&root) {
        println!("cargo:rustc-env=DIESCOPE_COMMIT={commit}");
    }
}
