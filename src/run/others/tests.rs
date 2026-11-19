use super::*;

/// A fake /proc in a folder of its own: each (pid, parent, name) gets a stat file, the
/// name written as raw bytes.
fn fake_proc(name: &str, procs: &[(u32, u32, &[u8])]) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("diescope-proc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (pid, ppid, comm) in procs {
        let dir = root.join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let mut line = format!("{pid} (").into_bytes();
        line.extend_from_slice(comm);
        line.extend_from_slice(format!(") S {ppid} {pid} {pid} 0 -1 4194304 0 0").as_bytes());
        std::fs::write(dir.join("stat"), line).unwrap();
    }
    root
}

/// The command's own workers, however deep, and Diescope's sampler aren't other load; a
/// compute process from elsewhere is; one whose stat can't be read can't be placed and
/// isn't counted; a process listed twice counts once; a list that couldn't be read counts
/// for nothing.
#[test]
fn other_load_is_outside_diescope_and_the_command() {
    let (init, shell, diescope, sampler, command) = (1, 900, 1000, 1001, 1002);
    // A 15-byte name the kernel cut in the middle of a 3-byte character.
    let cut: &[u8] = b"python3 \xe2\x9c";
    let proc = fake_proc(
        "other",
        &[
            (init, 0, b"systemd"),
            (shell, init, b"bash"),
            (diescope, shell, b"diescope"),
            (sampler, diescope, b"diescope"),
            (command, diescope, b"python3"),
            // The workload's GPU workers, two levels down, with tricky names.
            (1100, command, cut),
            (1101, 1100, b"pt worker (gpu) 1"),
            // Another user's job.
            (2000, init, b"llama-server"),
        ],
    );
    let ours = [diescope, command];
    assert_eq!(parent(&proc, 1100), Some(command), "a cut name reads");

    let mut only_ours = Others::default();
    only_ours.observe_in(&proc, Some(vec![sampler, command, 1100, 1101]), &ours);
    assert_eq!(only_ours.note(), None);

    let mut seen = Others::default();
    seen.observe_in(&proc, Some(vec![2000, 3000, 2000]), &ours);
    assert_eq!(seen.most, 1, "listed twice counts once; 3000 has no stat");
    assert_eq!(
        seen.note().as_deref(),
        Some(
            "1 other process holds a compute context on this GPU during the run; the chip \
             counters see the whole GPU, so their work is in these numbers"
        )
    );

    // A list that couldn't be read counts for nothing, and the most seen stands.
    seen.observe_in(&proc, None, &ours);
    assert_eq!(seen.most, 1);
    let mut two = Others::default();
    two.observe_in(&proc, Some(vec![2000, 2000, 1100]), &ours);
    two.observe_in(&proc, Some(vec![2000]), &ours);
    assert_eq!(two.most, 1);
    let mut many = Others::default();
    let procs = fake_proc(
        "many",
        &[(1, 0, b"a"), (2, 1, b"b"), (3, 1, b"c"), (4, 1, b"d")],
    );
    many.observe_in(&procs, Some(vec![2, 3, 4]), &[999]);
    assert!(many.note().unwrap().starts_with("3 other processes hold"));
    for d in [proc, procs] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// A loop in the parents ends the walk instead of hanging.
#[test]
fn a_parent_loop_ends() {
    let proc = fake_proc("loop", &[(10, 11, b"a"), (11, 10, b"b"), (12, 12, b"self")]);
    let mut o = Others::default();
    o.observe_in(&proc, Some(vec![10, 12]), &[999]);
    assert_eq!(o.most, 2);
    std::fs::remove_dir_all(&proc).unwrap();
}
