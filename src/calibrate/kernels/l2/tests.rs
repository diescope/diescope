use super::*;

#[test]
fn the_ptx_reads_past_l1_and_is_built_the_same_every_time() {
    let p = ptx();
    assert!(p.contains(&format!(".visible .entry {ENTRY}(")));
    assert_eq!(p.matches("ld.global.cg.v4.u32").count(), 1);
    assert_eq!(p.matches("ld.global.v4.u32").count(), 0);
    assert_eq!(p.matches("st.global.v4.u32").count(), 1);
    assert_eq!(p, ptx());
}

#[test]
fn the_sweeps_loop_sits_inside_the_stamps() {
    let p = ptx();
    let (start, end) = (
        p.find("%globaltimer").unwrap(),
        p.find("bar.sync 0;").unwrap(),
    );
    let (sweep, next) = (p.find("SWEEP:").unwrap(), p.find("bra SWEEP;").unwrap());
    assert!(start < sweep && next < end);
    assert!(p.contains(&format!("setp.lt.u32 %p2, %r9, {SWEEPS};")));
}

#[test]
fn the_buffers_together_are_a_quarter_of_l2() {
    assert_eq!(buffer_bytes(48 << 20).unwrap() * 2, 12 << 20);
    assert_eq!(buffer_bytes(1000).unwrap(), 112);
}

#[test]
fn an_unknown_l2_size_refuses_the_workload() {
    let err = buffer_bytes(0).unwrap_err().to_string();
    assert!(err.contains("no L2 size"), "{err}");
}

#[test]
fn a_set_under_one_vector_a_thread_is_copied_again_by_the_threads_past_it() {
    assert_eq!(
        sectors_per_pass(49_152, 72),
        72.0 * 1024.0 * f64::from(SWEEPS)
    );
    assert!(ptx().contains("rem.u64 %rd10, %rd10, %rd3;"));
}

#[test]
fn a_set_over_one_vector_a_thread_is_counted_as_it_is() {
    assert_eq!(sectors_per_pass(294_912, 46), 294_912.0 * f64::from(SWEEPS));
}

#[test]
fn the_set_stays_in_a_quarter_of_l2_when_it_is_under_one_vector_a_thread() {
    let l2 = 6u64 << 20;
    assert!(2 * buffer_bytes(l2).unwrap() as u64 <= l2 / 4);
    assert!(buffer_bytes(l2).unwrap() as u64 / 16 < 72 * u64::from(BLOCK));
}

#[test]
fn the_gb205_recording_counts_the_work_the_kernel_counts() {
    let r: serde_json::Value =
        serde_json::from_str(include_str!("../../testdata/gb205_full.json")).unwrap();
    for l in r["l2_loads"].as_array().unwrap() {
        let vectors = l["buffer_bytes"].as_u64().unwrap() / 16;
        let blocks = l["blocks"].as_u64().unwrap() as u32;
        let launched = l["passes"].as_f64().unwrap() * sectors_per_pass(vectors, blocks);
        assert_eq!(l["work"].as_f64().unwrap(), launched, "{l}");
    }
}
