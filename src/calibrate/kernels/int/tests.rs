use super::*;

/// The loop's text, from its label to its branch back.
fn body() -> String {
    let ptx = int_ptx();
    let after = ptx.split("LOOP:").nth(1).unwrap();
    after.split("bra LOOP").next().unwrap().to_string()
}

#[test]
fn each_unrolled_step_is_one_min_per_chain_into_the_next() {
    assert!(int_ptx().contains(&format!(".visible .entry {ENTRY}(")));
    let body = body();
    assert_eq!(
        body.matches("min.u32 %x1, %x1, %x2;").count(),
        UNROLL as usize
    );
    assert_eq!(
        body.matches("min.u32 %x8, %x8, %x1;").count(),
        UNROLL as usize
    );
}

#[test]
fn the_loop_issues_only_minimums_and_its_counter_and_compare() {
    let body = body();
    let others: Vec<&str> = (body.lines().map(str::trim))
        .filter(|l| !l.is_empty() && !l.starts_with("min.u32 %x"))
        .collect();
    assert_eq!(
        others,
        ["add.u32 %r3, %r3, 1;", "setp.lt.u32 %p1, %r3, %r1;", "@%p1"]
    );
}

#[test]
fn the_loop_issues_no_multiply_and_no_float() {
    let body = body();
    assert!(!body.contains("mul") && !body.contains("mad") && !body.contains(".f32"));
}

#[test]
fn the_entry_takes_the_launcher_parameters_in_order() {
    let ptx = int_ptx();
    assert!(ptx.contains("(.param .u64 out, .param .u32 iters, .param .u64 stamps)"));
}

/// The ALU-class instructions `ptxas -arch=sm_{arch}` compiles the loop body to, from
/// the SASS between the branch's target and the branch; `None` without the toolkit.
fn loop_ops(arch: u32) -> Option<std::collections::BTreeMap<String, u32>> {
    let dir = std::path::Path::new("/opt/cuda/bin");
    if !dir.join("ptxas").exists() || !dir.join("cuobjdump").exists() {
        return None;
    }
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = std::process::id();
    let tmp = std::env::temp_dir().join(format!("diescope-int-{id}-{arch}-{call}"));
    std::fs::create_dir_all(&tmp).unwrap();
    let (ptx, bin) = (tmp.join("k.ptx"), tmp.join("k.cubin"));
    std::fs::write(&ptx, int_ptx()).unwrap();
    let ok = std::process::Command::new(dir.join("ptxas"))
        .arg(format!("-arch=sm_{arch}"))
        .arg(&ptx)
        .arg("-o")
        .arg(&bin)
        .status()
        .unwrap();
    assert!(ok.success());
    let sass = std::process::Command::new(dir.join("cuobjdump"))
        .arg("-sass")
        .arg(&bin)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
    let text = String::from_utf8(sass.stdout).unwrap();
    let rows: Vec<(u32, &str, &str)> = text
        .lines()
        .filter_map(|l| {
            let (addr, rest) = l.trim().strip_prefix("/*")?.split_once("*/")?;
            let rest = rest.trim().split(';').next()?.trim();
            let rest = rest
                .strip_prefix('@')
                .map_or(rest, |r| r.split_once(' ').unwrap().1);
            let (op, args) = rest.split_once(' ').unwrap_or((rest, ""));
            Some((u32::from_str_radix(addr, 16).ok()?, op, args.trim()))
        })
        .collect();
    let jump = |args: &str| u32::from_str_radix(args.rsplit("0x").next()?.trim(), 16).ok();
    let (end, target) = rows
        .iter()
        .find_map(|(addr, op, args)| {
            let to = jump(args).filter(|t| t < addr && op.starts_with("BRA"))?;
            Some((*addr, to))
        })
        .expect("the SASS has a backward branch");
    let mut ops = std::collections::BTreeMap::new();
    for (addr, op, _) in &rows {
        if (target..end).contains(addr) {
            *ops.entry(op.to_string()).or_insert(0) += 1;
        }
    }
    Some(ops)
}

#[test]
fn the_loop_compiles_to_the_minimums_counted() {
    for arch in [86, 89, 120] {
        let Some(ops) = loop_ops(arch) else { return };
        let mins: u32 = (ops.iter())
            .filter(|(op, _)| op.contains("IMNMX"))
            .map(|(_, n)| n)
            .sum();
        assert_eq!(u64::from(mins), MINIMUMS_PER_PASS, "sm_{arch}: {ops:?}");
    }
}

/// The SASS ops that retire on the ALU pipe: integer and logic, not the uniform (`U`)
/// ones, which run beside it.
fn on_alu_pipe(op: &str) -> bool {
    let op = op.split('.').next().unwrap();
    [
        "IMNMX", "VIMNMX", "IADD", "ISETP", "LOP", "SHF", "SEL", "PRMT", "FLO", "POPC",
    ]
    .iter()
    .any(|p| op.starts_with(p))
}

#[test]
fn the_loop_issues_the_alu_instructions_each_row_counts() {
    for (sm, cc) in [(120, (12, 0)), (86, (8, 6)), (90, (9, 0)), (89, (8, 9))] {
        let Some(ops) = loop_ops(sm) else { continue };
        let alu: u32 = (ops.iter())
            .filter(|(op, _)| on_alu_pipe(op))
            .map(|(_, n)| n)
            .sum();
        let row = crate::calibrate::judge::measured(crate::calibrate::judge::int::UNIT, cc);
        assert_eq!(
            Some(f64::from(alu)),
            row.unwrap().per_step,
            "sm_{sm} {ops:?}"
        );
    }
}

#[test]
fn a_row_with_no_instructions_per_pass_is_an_error_naming_the_row() {
    assert_eq!(per_pass(Some(256.0)).unwrap(), 256.0);
    let e = per_pass(None).unwrap_err().to_string();
    assert_eq!(e, "the Int/logic row has no instructions per pass");
}
