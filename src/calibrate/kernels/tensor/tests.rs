use super::*;

#[test]
fn the_ptx_declares_the_entry_and_128_f16_mmas_a_pass() {
    let ptx = ptx();
    assert!(ptx.contains(&format!(".visible .entry {ENTRY}(")));
    assert!(ptx.contains(".target sm_80"));
    let mma = ptx
        .matches("mma.sync.aligned.m16n8k16.row.col.f16.f16.f16.f16")
        .count();
    assert_eq!(mma as u64, MMA_PER_PASS);
    assert_eq!(MMA_PER_PASS, 128);
}

#[test]
fn the_starts_differ_so_the_chains_are_not_merged() {
    let ptx = ptx();
    let mut values: Vec<&str> = (ptx.lines())
        .filter(|l| l.trim_start().starts_with("mov.b32 %c"))
        .filter_map(|l| l.split_once(", ")?.1.strip_suffix(';'))
        .collect();
    assert_eq!(values.len(), (CHAINS * 2) as usize);
    values.sort_unstable();
    values.dedup();
    assert_eq!(values.len(), (CHAINS * 2) as usize);
}

#[test]
fn every_accumulator_is_folded_into_the_guarded_store() {
    let ptx = ptx();
    for k in 0..CHAINS * 2 {
        assert!(ptx.contains(&format!("xor.b32 %x0, %x0, %c{k};")));
    }
}

#[test]
fn a_pass_launches_every_warps_mmas_at_the_rows_pipe_cycles_each() {
    assert_eq!(pipe_cycles_per_pass(1, 16.0), 32.0 * 128.0 * 16.0);
    assert_eq!(pipe_cycles_per_pass(46, 16.0), 46.0 * 32.0 * 128.0 * 16.0);
    assert_eq!(pipe_cycles_per_pass(1, 8.0), 32.0 * 128.0 * 8.0);
}

#[test]
fn a_row_with_no_pipe_cycles_per_mma_is_an_error_naming_the_row() {
    assert_eq!(per_mma(Some(16.0)).unwrap(), 16.0);
    let e = per_mma(None).unwrap_err().to_string();
    assert_eq!(e, "the Tensor row has no pipe-cycles per MMA");
}

#[test]
fn the_10_3_row_launches_the_pipe_cycles_the_b300_run_counted() {
    let row = crate::calibrate::judge::measured("Tensor", (10, 3)).unwrap();
    let per_mma = per_mma(row.per_step).unwrap();
    let loads = crate::calibrate::recording::load("gb110_b300").unwrap();
    for p in loads.loads("tensor_loads").unwrap() {
        let launched = pipe_cycles_per_pass(p.blocks, per_mma) * p.passes.unwrap() as f64;
        let counted = p.work * 8.0 / 6.0;
        let off = (launched / counted - 1.0).abs();
        assert!(
            off < 1e-3,
            "{} blocks: {launched} against {counted}",
            p.blocks
        );
    }
}
