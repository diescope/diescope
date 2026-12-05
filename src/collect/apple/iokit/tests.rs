use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static RELEASES: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn count_release(_: CfRef) {
    RELEASES.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn null_is_none_and_a_valid_object_releases_once() {
    assert!(Owned::new(lib().unwrap(), std::ptr::null()).is_none());
    assert_eq!(RELEASES.load(Ordering::SeqCst), 0);
    let object = 8usize as CfRef;
    drop(Owned(count_release, object));
    assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
}
