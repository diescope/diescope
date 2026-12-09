use std::path::{Path, PathBuf};
use std::process::Command;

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
    println!("cargo:rerun-if-changed={}", root.join("build.rs").display());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("src/collect/apple/probe_load.m").display()
    );
    probe_load(&root);
}
