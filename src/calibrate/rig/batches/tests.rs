//! Tests of `Batches::record`.

use super::*;

#[test]
fn a_settling_batch_sizes_the_next_ones_by_the_fastest_so_far() {
    let mut b = Batches::default();
    assert_eq!(b.record(false, 100.0, 10.0, 10, 0), Some(10.0));
    assert_eq!(b.record(false, 100.0, 20.0, 30, 10), Some(10.0));
    assert_eq!(b.record(true, 100.0, 10.0, 40, 30), None);
    assert_eq!(b.window, Some((30, 40)));
    assert_eq!(b.work, 100.0);
}
