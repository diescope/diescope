use super::*;

fn loop_body(p: &str) -> &str {
    let start = p.find("LOOP:").unwrap();
    let end = p.find("bra LOOP;").unwrap();
    &p[start..end]
}

#[test]
fn the_loop_has_the_accesses_whose_wavefronts_it_counts() {
    let body = loop_body(&ptx()).to_string();
    let loads = body.matches("ld.volatile.shared.v4.u32").count() as u64;
    let stores = body.matches("st.volatile.shared.v4.u32").count() as u64;
    assert_eq!(
        (loads + stores) * WAVEFRONTS_PER_ACCESS,
        WAVEFRONTS_PER_PASS
    );
    assert_eq!(WAVEFRONTS_PER_PASS, 128);
}

#[test]
fn every_access_is_volatile_128_bit_and_on_16_byte_slots() {
    let p = ptx();
    assert_eq!(
        p.matches("ld.shared").count() + p.matches("st.shared").count(),
        0
    );
    assert_eq!(p.matches(".shared.u32").count(), 0);
    assert!(p.contains("shl.b32 %r2, %r2, 4;"));
}

#[test]
fn a_warp_access_is_four_wavefronts_of_128_bytes() {
    assert_eq!(WAVEFRONTS_PER_ACCESS, 4);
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

#[test]
fn the_registers_declared_cover_every_one_the_loop_names() {
    let p = ptx();
    let last = 6 + 4 * ROWS - 1;
    assert!(p.contains(&format!(".reg .b32 %r<{}>;", last + 1)));
    assert!(p.contains(&format!("%r{last}")));
}
