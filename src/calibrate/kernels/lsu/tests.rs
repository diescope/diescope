use super::*;

fn loop_body(p: &str) -> &str {
    let start = p.find("LOOP:").unwrap();
    let end = p.find("bra LOOP;").unwrap();
    &p[start..end]
}

#[test]
fn the_loop_has_the_warp_instructions_it_counts() {
    let body = loop_body(&ptx()).to_string();
    let loads = body.matches("ld.volatile.shared.u32").count() as u64;
    let stores = body.matches("st.volatile.shared.u32").count() as u64;
    assert_eq!(loads + stores, WARP_INSTRUCTIONS_PER_PASS);
    assert_eq!(WARP_INSTRUCTIONS_PER_PASS, 128);
}

#[test]
fn every_access_is_volatile_and_on_consecutive_words() {
    let p = ptx();
    assert_eq!(
        p.matches("ld.shared").count() + p.matches("st.shared").count(),
        0
    );
    assert!(p.contains("shl.b32 %r2, %r2, 2;"));
}

#[test]
fn the_buffers_fit_the_dynamic_shared_memory_the_rig_gives() {
    let two = 2 * ROWS * ROW_BYTES;
    assert!(two <= 48 * 1024, "{two}");
}

#[test]
fn the_end_stamp_comes_after_the_loop_and_the_ptx_is_built_the_same_way_twice() {
    let p = ptx();
    assert!(p.find("bra LOOP;").unwrap() < p.find("bar.sync 0;").unwrap());
    assert_eq!(p, ptx());
}
