//! `scripts/check-tree.sh` and the gate step that runs it, on throwaway repositories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A forbidden path, spelled in two halves so this file does not carry it.
fn forbidden() -> String {
    "/ho|me/zed".replace('|', "")
}

/// Variables that point Git at a repository, which a hook exports.
const GIT_REPO_VARS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
];

const SCRIPTS: [&str; 4] = [
    "check.sh",
    "check-tree.sh",
    "blocked-words.sh",
    "check-commit-body.sh",
];

/// A repository under a folder whose name has a space, holding the scripts and fixtures.
struct Repo(PathBuf, Vec<(&'static str, String)>);

impl Repo {
    fn new(name: &str) -> Repo {
        let root = std::env::temp_dir().join(format!("tree scan {name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("scripts")).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR"));
        for s in SCRIPTS {
            fs::copy(src.join("scripts").join(s), root.join("scripts").join(s)).unwrap();
        }
        let fx = root.join("tests/fixtures/tree-scan");
        fs::create_dir_all(&fx).unwrap();
        for f in ["planted.md", "clean.md"] {
            fs::copy(src.join("tests/fixtures/tree-scan").join(f), fx.join(f)).unwrap();
        }
        let repo = Repo(root, Vec::new());
        repo.git(&["init", "-q"]);
        repo
    }

    /// A command in the repository, with Git's repository variables cleared. `self.1` is
    /// what a calling hook exports, set first so the clearing is what keeps it out.
    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.envs(self.1.iter().map(|(k, v)| (*k, v)));
        for var in GIT_REPO_VARS {
            cmd.env_remove(var);
        }
        cmd.current_dir(&self.0);
        cmd
    }

    fn git(&self, args: &[&str]) {
        let status = self
            .command("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn write(&self, path: &str, text: &str) {
        let at = self.0.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    fn commit(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
    }

    fn run(&self, script: &str, args: &[&str]) -> (i32, String, String) {
        let out: Output = self
            .command("bash")
            .arg(format!("scripts/{script}"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_gate_scans_the_tree_when_it_is_given_a_base() {
    let repo = Repo::new("gate");
    repo.write("README.md", "clean\n");
    repo.commit("base");
    repo.write("notes.md", &format!("see {}\n", forbidden()));
    repo.commit("add notes");
    let (code, out, _) = repo.run("check.sh", &["HEAD~1"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("notes.md:1: "), "{out}");
    assert!(out.ends_with("check: fail\n"), "{out}");
}

#[test]
fn a_checkout_path_with_a_space_still_scans() {
    let repo = Repo::new("space");
    repo.write("a b.md", &format!("{}\n", forbidden()));
    repo.commit("add");
    let (code, out, err) = repo.run("check-tree.sh", &[]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(out.contains("a b.md:1: "), "{out}");
    repo.write("a b.md", "clean\n");
    repo.commit("clean");
    let (code, out, err) = repo.run("check-tree.sh", &[]);
    assert_eq!((code, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("allow entry matches no hit"), "{err}");
}

#[test]
fn a_missing_input_fails_naming_it() {
    let repo = Repo::new("missing");
    let (code, out, err) = repo.run("check-tree.sh", &["no-such-file.md"]);
    assert_eq!(code, 1, "{out}");
    assert!(!out.contains("tree: ok"), "{out}");
    assert!(err.contains("cannot scan no-such-file.md"), "{err}");
}

#[test]
fn an_unreadable_input_fails_naming_it() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new("unreadable");
    repo.write("locked.md", "clean\n");
    let at = repo.0.join("locked.md");
    fs::set_permissions(&at, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&at).is_ok() {
        return;
    }
    let (code, out, err) = repo.run("check-tree.sh", &["locked.md"]);
    assert_eq!(code, 1, "{out}");
    assert!(!out.contains("tree: ok"), "{out}");
    assert!(err.contains("cannot scan locked.md"), "{err}");
}

/// A path an allow entry covers, the text it allows and a forbidden word to put beside it.
const ALLOWED: [(&str, &str); 5] = [
    ("scripts/x.sh", "echo $|1"),
    ("README.md", "~|/.cache"),
    ("tests/run.rs", "/ho|me/ana"),
    ("docs/persona.md", "most con|tainer ren|tals (Run|Pod pods)"),
    ("Cargo.lock", "clap_buil|der"),
];

#[test]
fn allowed_text_beside_a_forbidden_path_still_fails() {
    let repo = Repo::new("mixed");
    for (path, allowed) in ALLOWED {
        let allowed = allowed.replace('|', "");
        repo.write(path, &format!("{allowed}\n{allowed} {}\n", forbidden()));
    }
    repo.commit("mixed");
    let (code, out, _) = repo.run("check-tree.sh", &[]);
    assert_eq!(code, 1, "{out}");
    for (path, _) in ALLOWED {
        assert!(out.contains(&format!("{path}:2: ")), "{path}: {out}");
        assert!(!out.contains(&format!("{path}:1: ")), "{path}: {out}");
    }
}

#[test]
fn a_hook_environment_does_not_reach_the_callers_repository() {
    let caller = Repo::new("caller");
    caller.write("kept.md", "clean\n");
    caller.commit("first");
    let head = |r: &Repo| {
        let out = r
            .command("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = head(&caller);
    let mut repo = Repo::new("scratch");
    let dir = caller.0.join(".git");
    repo.1 = vec![
        ("GIT_DIR", dir.display().to_string()),
        ("GIT_WORK_TREE", caller.0.display().to_string()),
        ("GIT_INDEX_FILE", dir.join("index").display().to_string()),
    ];
    repo.write("README.md", "clean\n");
    repo.commit("scratch");
    let (code, out, err) = repo.run("check-tree.sh", &[]);
    assert_eq!(code, 1, "{out}{err}");
    assert_eq!(head(&caller), before);
    assert!(head(&repo).trim().len() == 40 && head(&repo) != before);
}

#[test]
fn a_failing_commit_body_self_test_removes_its_scratch_repo() {
    let mut repo = Repo::new("scratch-clean");
    let tmp = repo.0.join("tmp");
    let shim = repo.0.join("shim");
    fs::create_dir_all(&tmp).unwrap();
    fs::create_dir_all(&shim).unwrap();
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(real.stdout).unwrap();
    let reached = repo.0.join("commit-reached");
    let fake = format!(
        "#!/bin/sh\nfor a; do [ \"$a\" = commit ] && {{ touch '{}'; exit 1; }}; done\nexec '{}' \"$@\"\n",
        reached.display(),
        real.trim()
    );
    fs::write(shim.join("git"), fake).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(shim.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", shim.display(), std::env::var("PATH").unwrap());
    repo.1 = vec![("PATH", path), ("TMPDIR", tmp.display().to_string())];
    let (code, out, err) = repo.run("check-commit-body.sh", &[]);
    assert!(reached.exists(), "{out}{err}");
    assert_eq!(code, 1, "{out}{err}");
    assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
}

#[test]
fn a_hook_environment_does_not_reach_the_commit_body_self_test() {
    let caller = Repo::new("body-caller");
    caller.write("kept.md", "clean\n");
    caller.commit("first");
    caller.write("dirty.md", "pending\n");
    let dir = caller.0.join(".git");
    let state = || {
        let git = |args: &[&str]| {
            let out = caller.command("git").args(args).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        (
            git(&["rev-parse", "HEAD"]),
            git(&["status", "--porcelain"]),
            fs::read(dir.join("index")).unwrap(),
            git(&["rev-list", "--all", "--count"]),
        )
    };
    let before = state();
    let repo = Repo::new("body-scratch");
    let out = Command::new("bash")
        .arg("scripts/check-commit-body.sh")
        .env("GIT_DIR", &dir)
        .env("GIT_WORK_TREE", &caller.0)
        .env("GIT_INDEX_FILE", dir.join("index"))
        .current_dir(&repo.0)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(!text.contains("self-test failed"), "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(state() == before);
}
