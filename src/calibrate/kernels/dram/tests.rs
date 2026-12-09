use super::*;

#[test]
fn the_ptx_copies_16_bytes_a_step_and_is_built_the_same_every_time() {
    let p = ptx();
    assert!(p.contains(&format!(".visible .entry {ENTRY}(")));
    assert_eq!(p.matches("ld.global.v4.u32").count(), 1);
    assert_eq!(p.matches("st.global.v4.u32").count(), 1);
    assert_eq!(p, ptx());
}

#[test]
fn the_end_stamp_comes_after_the_copy_loop() {
    let p = ptx();
    assert!(p.find("bra LOOP;").unwrap() < p.find("bar.sync 0;").unwrap());
}

#[test]
fn the_buffers_miss_l2_and_leave_memory_free() {
    assert_eq!(buffer_bytes(6 << 20, 24 << 30).unwrap(), 256 << 20);
    assert_eq!(buffer_bytes(96 << 20, 48 << 30).unwrap(), 768 << 20);
    assert_eq!(buffer_bytes(6 << 20, 400 << 20).unwrap(), 100 << 20);
}

#[test]
fn free_memory_that_cannot_hold_buffers_well_above_l2_refuses_the_workload() {
    let l2 = 96 << 20;
    let need = 4 * l2;
    assert!(buffer_bytes(l2, 4 * need).is_ok());
    let err = buffer_bytes(l2, 4 * need - 64).unwrap_err().to_string();
    assert!(err.contains(&format!("at least {need} bytes")), "{err}");
    assert!(
        err.contains(&format!("{} free bytes", 4 * need - 64)),
        "{err}"
    );
}
