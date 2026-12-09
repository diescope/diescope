use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

/// What the stand-in for the system libraries answers, and what it was asked.
struct World {
    copy: bool,
    sub: bool,
    subbed: bool,
    samples: VecDeque<bool>,
    delta: bool,
    has_channels: bool,
    channels: Vec<(&'static str, &'static str, Vec<i64>)>,
    next: usize,
    made: Vec<usize>,
    released: Vec<usize>,
}

impl World {
    fn new() -> World {
        World {
            copy: true,
            sub: true,
            subbed: true,
            samples: VecDeque::new(),
            delta: true,
            has_channels: true,
            channels: vec![("GPU Stats", "GPUPH", vec![10, 20, 30])],
            next: 0x1000,
            made: Vec::new(),
            released: Vec::new(),
        }
    }

    fn object(&mut self) -> CfRef {
        self.next += 8;
        self.made.push(self.next);
        self.next as CfRef
    }
}

thread_local! {
    static WORLD: RefCell<World> = RefCell::new(World::new());
}

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    WORLD.with(|w| f(&mut w.borrow_mut()))
}

const CHANNEL: usize = 0x80_0000;
const TEXT: usize = 0x100_0000;

fn maybe(on: bool) -> CfRef {
    if on {
        world(World::object)
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn string_create(_: CfRef, _: *const c_char, _: u32) -> CfRef {
    maybe(true)
}

unsafe extern "C" fn string_get(s: CfRef, buf: *mut c_char, _: isize, _: u32) -> u8 {
    let at = s as usize;
    if at < TEXT {
        return 0;
    }
    let (i, name) = ((at - TEXT) / 2, (at - TEXT) % 2 == 1);
    let text = world(|w| {
        let c = &w.channels[i];
        if name {
            c.1
        } else {
            c.0
        }
    });
    for (k, b) in text.bytes().chain([0]).enumerate() {
        unsafe { *buf.add(k) = b as c_char };
    }
    1
}

unsafe extern "C" fn release(p: CfRef) {
    world(|w| w.released.push(p as usize));
}

unsafe extern "C" fn dict_get(_: CfRef, _: CfRef) -> CfRef {
    if world(|w| w.has_channels) {
        0x90_0000 as CfRef
    } else {
        std::ptr::null()
    }
}

unsafe extern "C" fn array_count(_: CfRef) -> isize {
    world(|w| w.channels.len() as isize)
}

unsafe extern "C" fn array_get(_: CfRef, i: isize) -> CfRef {
    (CHANNEL + i as usize) as CfRef
}

unsafe extern "C" fn channel_group(ch: CfRef) -> CfRef {
    (TEXT + (ch as usize - CHANNEL) * 2) as CfRef
}

unsafe extern "C" fn channel_name(ch: CfRef) -> CfRef {
    (TEXT + (ch as usize - CHANNEL) * 2 + 1) as CfRef
}

unsafe extern "C" fn state_count(ch: CfRef) -> i32 {
    world(|w| w.channels[ch as usize - CHANNEL].2.len() as i32)
}

unsafe extern "C" fn state_residency(ch: CfRef, s: i32) -> i64 {
    world(|w| w.channels[ch as usize - CHANNEL].2[s as usize])
}

unsafe extern "C" fn copy_channels(_: CfRef, _: CfRef, _: u64, _: u64, _: u64) -> CfMut {
    maybe(world(|w| w.copy)) as CfMut
}

unsafe extern "C" fn subscribe(_: CfRef, _: CfMut, out: *mut CfMut, _: u64, _: CfRef) -> CfRef {
    let (sub, subbed) = world(|w| (w.sub, w.subbed));
    unsafe { *out = maybe(subbed) as CfMut };
    maybe(sub)
}

unsafe extern "C" fn samples(_: CfRef, _: CfMut, _: CfRef) -> CfRef {
    maybe(world(|w| w.samples.pop_front().unwrap_or(true)))
}

unsafe extern "C" fn samples_delta(_: CfRef, _: CfRef, _: CfRef) -> CfRef {
    maybe(world(|w| w.delta))
}

unsafe extern "C" fn none_ref(_: CfRef) -> usize {
    0
}

unsafe extern "C" fn no_type() -> usize {
    0
}

unsafe extern "C" fn no_len(_: CfRef) -> isize {
    0
}

unsafe extern "C" fn no_ptr(_: CfRef) -> *const u8 {
    std::ptr::null()
}

unsafe extern "C" fn no_number(_: CfRef, _: isize, _: *mut c_void) -> u8 {
    0
}

unsafe extern "C" fn no_matching(_: *const c_char) -> CfMut {
    std::ptr::null_mut()
}

unsafe extern "C" fn no_service(_: u32, _: CfMut) -> u32 {
    0
}

unsafe extern "C" fn no_property(_: u32, _: CfRef, _: CfRef, _: u32) -> CfRef {
    std::ptr::null()
}

unsafe extern "C" fn no_class(_: u32, _: *mut c_char) -> c_int {
    -1
}

unsafe extern "C" fn no_object(_: u32) -> c_int {
    0
}

static FAKE: Lib = Lib {
    _libs: Vec::new(),
    string_create,
    string_get,
    release,
    dict_get,
    array_count,
    array_get,
    type_of: none_ref,
    data_type: no_type,
    data_len: no_len,
    data_ptr: no_ptr,
    number_type: no_type,
    number_get: no_number,
    service_matching: no_matching,
    service_by_name: no_matching,
    matching_service: no_service,
    entry_property: no_property,
    object_class: no_class,
    object_release: no_object,
    copy_channels,
    subscribe,
    samples,
    samples_delta,
    channel_group,
    channel_name,
    state_count,
    state_residency,
};

fn fresh() {
    world(|w| *w = World::new());
}

/// Every object the code acquired was released, each once.
fn all_released_once() {
    let (mut made, mut released) = world(|w| (w.made.clone(), w.released.clone()));
    made.sort_unstable();
    released.sort_unstable();
    assert_eq!(made, released);
}

fn opened_error(why: &str) {
    let e = Reader::open_with(&FAKE).err().unwrap();
    assert!(format!("{e:#}").contains(why), "{e:#}");
    all_released_once();
}

#[test]
fn null_is_none_and_a_valid_object_releases_once() {
    fresh();
    assert!(Owned::new(&FAKE, std::ptr::null()).is_none());
    assert!(world(|w| w.released.is_empty()));
    drop(Owned::new(&FAKE, 8usize as CfRef).unwrap());
    assert_eq!(world(|w| w.released.clone()), [8]);
}

#[test]
fn missing_channels_fail_the_open_and_release_what_was_made() {
    fresh();
    world(|w| w.copy = false);
    opened_error("IOReport has no GPU Stats channels");
}

#[test]
fn a_failed_subscription_fails_the_open_and_releases_what_was_made() {
    for (sub, subbed) in [(false, false), (true, false), (false, true)] {
        fresh();
        world(|w| (w.sub, w.subbed) = (sub, subbed));
        opened_error("couldn't subscribe to IOReport's GPU channels");
    }
}

#[test]
fn a_missing_first_sample_fails_the_open_and_releases_what_was_made() {
    fresh();
    world(|w| w.samples.push_back(false));
    opened_error("IOReport gave no sample");
}

#[test]
fn a_reader_that_opens_reads_gpuph_and_releases_all_it_made() {
    fresh();
    let mut reader = Reader::open_with(&FAKE).unwrap();
    let iv = reader.read().unwrap();
    assert_eq!(iv.residency, [10, 20, 30]);
    drop(reader);
    all_released_once();
}

#[test]
fn a_failed_read_names_what_was_missing_and_releases_what_it_took() {
    type Change = fn(&mut World);
    let cases: [(&str, Change); 4] = [
        ("IOReport gave no sample", |w| w.samples.push_back(false)),
        ("IOReport gave no delta", |w| w.delta = false),
        ("IOReport's delta has no channels", |w| {
            w.has_channels = false
        }),
        ("no GPU Stats / GPUPH channel", |w| {
            w.channels = vec![("GPU Stats", "GPUPL", vec![1, 2])]
        }),
    ];
    for (why, change) in cases {
        fresh();
        let mut reader = Reader::open_with(&FAKE).unwrap();
        world(|w| {
            w.samples.clear();
            change(w);
        });
        let e = reader.read().unwrap_err();
        assert!(format!("{e:#}").contains(why), "{why}: {e:#}");
        drop(reader);
        all_released_once();
    }
}

#[test]
fn channels_other_than_gpuph_are_ignored_and_two_gpuph_add() {
    fresh();
    world(|w| {
        w.channels = vec![
            ("GPU Stats", "GPUPH", vec![1, 2, 3]),
            ("GPU Stats", "GPUPH", vec![10, 20, 30]),
            ("Energy Model", "GPU", vec![99, 99, 99]),
        ]
    });
    let mut reader = Reader::open_with(&FAKE).unwrap();
    assert_eq!(reader.read().unwrap().residency, [11, 22, 33]);
    world(|w| w.channels[1].2 = vec![1, 1]);
    let e = reader.read().unwrap_err();
    assert!(format!("{e:#}").contains("lists GPUPH twice"), "{e:#}");
}
