use super::*;

unsafe extern "C" fn version_1_4_2(a: *mut u32, b: *mut u32, c: *mut u32) -> Status {
    unsafe { (*a, *b, *c) = (1, 4, 2) };
    SUCCESS
}

unsafe extern "C" fn version_1_1_0(a: *mut u32, b: *mut u32, c: *mut u32) -> Status {
    unsafe { (*a, *b, *c) = (1, 1, 0) };
    SUCCESS
}

extern "C" fn some_symbol() {}

/// The tested version loads: every counter symbol is looked up, and none is called.
#[test]
fn a_tested_sdk_resolves_every_symbol() {
    let looked_up = std::cell::RefCell::new(Vec::new());
    let lookup = |name: &[u8]| -> Result<*mut c_void> {
        looked_up.borrow_mut().push(name.to_vec());
        Ok(if name == b"rocprofiler_get_version" {
            version_1_1_0 as GetVersion as *mut c_void
        } else {
            some_symbol as extern "C" fn() as *mut c_void
        })
    };
    let (_sdk, version) = load_sdk(&lookup).expect("1.1.0 loads");
    assert_eq!(version, (1, 1, 0));
    let looked_up = looked_up.borrow();
    assert_eq!(looked_up[0], b"rocprofiler_get_version");
    for name in [
        &b"rocprofiler_force_configure"[..],
        b"rocprofiler_sample_device_counting_service",
    ] {
        assert!(looked_up.iter().any(|n| n == name));
    }
    assert_eq!(looked_up.len(), 16);
}

unsafe extern "C" fn version_1_1_0_but_failed(
    major: *mut u32,
    minor: *mut u32,
    patch: *mut u32,
) -> Status {
    unsafe {
        *major = 1;
        *minor = 1;
        *patch = 0;
    }
    3
}

/// A version query that reports 1.1.0 and fails is not taken as 1.1.0: its status is
/// named, and no later symbol is looked up.
#[test]
fn a_failed_version_query_is_named_and_no_other_symbol_is_looked_up() {
    let looked_up = std::cell::RefCell::new(Vec::new());
    let lookup = |name: &[u8]| -> Result<*mut c_void> {
        looked_up.borrow_mut().push(name.to_vec());
        if name == b"rocprofiler_get_version" {
            Ok(version_1_1_0_but_failed as GetVersion as *mut c_void)
        } else {
            Ok(some_symbol as extern "C" fn() as *mut c_void)
        }
    };
    let e = load_sdk(&lookup).err().expect("refused").to_string();
    assert_eq!(e, "rocprofiler_get_version failed with status 3");
    assert_eq!(
        *looked_up.borrow(),
        vec![b"rocprofiler_get_version".to_vec()]
    );
}

/// A release other than 1.1.0 loads when it has every function: ROCm 10.2's 1.4.2.
#[test]
fn a_newer_sdk_loads_when_it_has_every_symbol() {
    let lookup = |name: &[u8]| -> Result<*mut c_void> {
        Ok(if name == b"rocprofiler_get_version" {
            version_1_4_2 as GetVersion as *mut c_void
        } else {
            some_symbol as extern "C" fn() as *mut c_void
        })
    };
    let (_sdk, version) = load_sdk(&lookup).expect("1.4.2 loads");
    assert_eq!(version, (1, 4, 2));
}

/// A release without a function diescope calls is refused, naming the function.
#[test]
fn an_sdk_missing_a_symbol_is_refused_by_name() {
    let lookup = |name: &[u8]| -> Result<*mut c_void> {
        match name {
            b"rocprofiler_get_version" => Ok(version_1_4_2 as GetVersion as *mut c_void),
            b"rocprofiler_query_counter_info" => bail!("undefined symbol: {}", "query"),
            _ => Ok(some_symbol as extern "C" fn() as *mut c_void),
        }
    };
    let e = load_sdk(&lookup).err().expect("refused").to_string();
    assert!(e.contains("undefined symbol: query"), "{e}");
}

/// Every value the recorded 1.1.0 layout gives that this file hard-codes, from
/// `testdata/rocprof-abi.txt`: the SDK's struct sizes, member offsets and enum values as
/// the MI300X printed them. A line is either checked against its constant here or named
/// in `NOT_USED`, so a new SDK's capture can't differ unnoticed.
#[test]
fn the_constants_match_the_recorded_1_1_0_layout() {
    use std::mem::{offset_of, size_of};
    let record = include_str!("../../testdata/rocprof-abi.txt");
    let recorded: std::collections::BTreeMap<&str, &str> = record
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| l.rsplit_once(' ').expect("`kind name value`"))
        .collect();
    assert_eq!(
        recorded.len(),
        record.lines().filter(|l| !l.starts_with('#')).count()
    );

    assert_eq!(recorded["version"], "1.1.0");

    let u32_size = |_: &u32| size_of::<u32>();
    let checked: &[(&str, usize)] = &[
        ("size rocprofiler_agent_v0_t", AGENT_SIZE),
        ("offset rocprofiler_agent_v0_t.id", AGENT_ID),
        ("offset rocprofiler_agent_v0_t.type", AGENT_TYPE),
        ("offset rocprofiler_agent_v0_t.num_xcc", AGENT_NUM_XCC),
        (
            "offset rocprofiler_agent_v0_t.location_id",
            AGENT_LOCATION_ID,
        ),
        ("offset rocprofiler_agent_v0_t.domain", AGENT_DOMAIN),
        ("size rocprofiler_counter_info_v1_t", COUNTER_INFO_SIZE),
        (
            "offset rocprofiler_counter_info_v1_t.name",
            COUNTER_INFO_NAME,
        ),
        (
            "offset rocprofiler_counter_info_v1_t.dimensions_instances_count",
            COUNTER_INFO_INSTANCES,
        ),
        ("size rocprofiler_counter_record_t", size_of::<Record>()),
        (
            "offset rocprofiler_counter_record_t.id",
            offset_of!(Record, id),
        ),
        (
            "offset rocprofiler_counter_record_t.counter_value",
            offset_of!(Record, counter_value),
        ),
        ("offset rocprofiler_counter_info_v1_t.size", 0),
        ("size rocprofiler_callback_thread_t", size_of::<u64>()),
        ("size rocprofiler_user_data_t", size_of::<u64>()),
        ("size rocprofiler_status_t", size_of::<Status>()),
        ("size rocprofiler_agent_type_t", u32_size(&AGENT_TYPE_GPU)),
        ("value ROCPROFILER_STATUS_SUCCESS", SUCCESS as usize),
        (
            "value ROCPROFILER_STATUS_ERROR_HSA_NOT_LOADED",
            ERROR_HSA_NOT_LOADED as usize,
        ),
        (
            "value ROCPROFILER_AGENT_INFO_VERSION_0",
            AGENT_INFO_VERSION_0 as usize,
        ),
        ("value ROCPROFILER_AGENT_TYPE_GPU", AGENT_TYPE_GPU as usize),
        (
            "value ROCPROFILER_COUNTER_INFO_VERSION_1",
            COUNTER_INFO_VERSION_1 as usize,
        ),
        (
            "value ROCPROFILER_COUNTER_FLAG_NONE",
            COUNTER_FLAG_NONE as usize,
        ),
        (
            "value ROCPROFILER_BUFFER_POLICY_LOSSLESS",
            BUFFER_POLICY_LOSSLESS as usize,
        ),
    ];
    for (key, ours) in checked {
        let theirs: usize = recorded
            .get(key)
            .unwrap_or_else(|| panic!("{key} isn't in the record"))
            .parse()
            .unwrap();
        assert_eq!(*ours, theirs, "{key}");
    }

    const NOT_USED: &[&str] = &[
        "offset rocprofiler_agent_v0_t.size",
        "offset rocprofiler_agent_v0_t.cu_count",
        "offset rocprofiler_agent_v0_t.name",
    ];
    for line in NOT_USED {
        assert!(recorded.contains_key(line), "{line} isn't in the record");
    }
    for line in recorded.keys() {
        assert!(
            *line == "version" || NOT_USED.contains(line) || checked.iter().any(|(k, _)| k == line),
            "{line} is recorded but neither checked nor listed as not used"
        );
    }
}

#[test]
fn the_counter_info_buffer_is_aligned_for_its_pointers() {
    assert_eq!(std::mem::align_of::<InfoBuf>(), 8);
}

/// The layouts diescope reads, per SDK, from compiling the ABI probe against each
/// release's headers: (version, `rocprofiler_agent_v0_t` size, its `id`, `type`,
/// `num_xcc`, `location_id` and `domain` offsets, `rocprofiler_counter_record_t` size,
/// `rocprofiler_counter_info_v1_t` size, its `name` and `dimensions_instances_count`
/// offsets). 1.3.2 appended `spm_support` and padding to the counter info.
#[test]
fn each_known_sdk_layout_fits_what_is_read() {
    for (version, agent, fields, record, info, name, instances) in [
        ("1.1.0", 312, [8, 16, 68, 108, 112], 40, 88, 16, 72),
        ("1.4.2", 312, [8, 16, 68, 108, 112], 40, 96, 16, 72),
    ] {
        let read = [
            AGENT_ID,
            AGENT_TYPE,
            AGENT_NUM_XCC,
            AGENT_LOCATION_ID,
            AGENT_DOMAIN,
        ];
        assert_eq!((AGENT_SIZE, read), (agent, fields), "{version}");
        assert_eq!(std::mem::size_of::<Record>(), record, "{version}");
        assert!(std::mem::size_of::<InfoBuf>() >= info, "{version}");
        assert_eq!(
            (COUNTER_INFO_NAME, COUNTER_INFO_INSTANCES),
            (name, instances),
            "{version}"
        );
        assert!(instances + 8 <= info, "{version}");
    }
}

#[test]
fn a_missing_library_is_named() {
    let e = open_lib("libdiescope-absent.so.1")
        .err()
        .unwrap()
        .to_string();
    assert!(
        e.starts_with("libdiescope-absent.so.1 not found; tried "),
        "{e}"
    );
    assert!(e.contains("dlopen failed"), "{e}");
}

/// What the fake SDK answers and how often it was called.
pub(in crate::collect::amd::rocprof) struct Fake {
    pub(in crate::collect::amd::rocprof) agents: Vec<(bool, u32, u32, u32)>,
    pub(in crate::collect::amd::rocprof) query: Status,
    pub(in crate::collect::amd::rocprof) context: Status,
    pub(in crate::collect::amd::rocprof) iterate: Status,
    pub(in crate::collect::amd::rocprof) start: Status,
    pub(in crate::collect::amd::rocprof) set: Status,
    pub(in crate::collect::amd::rocprof) stop: Status,
    pub(in crate::collect::amd::rocprof) sample: Status,
    pub(in crate::collect::amd::rocprof) count: usize,
    pub(in crate::collect::amd::rocprof) id_status: Status,
    pub(in crate::collect::amd::rocprof) starts: usize,
    pub(in crate::collect::amd::rocprof) stops: usize,
    pub(in crate::collect::amd::rocprof) fail: &'static str,
    pub(in crate::collect::amd::rocprof) calls: Vec<&'static str>,
}

const FAKE_OK: Fake = Fake {
    agents: Vec::new(),
    query: SUCCESS,
    context: SUCCESS,
    iterate: SUCCESS,
    start: SUCCESS,
    set: SUCCESS,
    stop: SUCCESS,
    sample: SUCCESS,
    count: 0,
    id_status: SUCCESS,
    starts: 0,
    stops: 0,
    fail: "",
    calls: Vec::new(),
};

pub(in crate::collect::amd::rocprof) static FAKE: Mutex<Fake> = Mutex::new(FAKE_OK);
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Holds the fake for one test, reset, so tests that share it run one at a time.
pub(in crate::collect::amd::rocprof) fn fake() -> std::sync::MutexGuard<'static, ()> {
    let g = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *FAKE.lock().unwrap() = Fake { ..FAKE_OK };
    g
}

fn state() -> std::sync::MutexGuard<'static, Fake> {
    FAKE.lock().unwrap()
}

const FAILED: Status = 9;

/// Logs a call of the fake and answers `FAILED` when the test named it to fail.
fn call(name: &'static str) -> Status {
    let mut f = state();
    f.calls.push(name);
    if f.fail == name {
        FAILED
    } else {
        SUCCESS
    }
}

unsafe extern "C" fn fake_force(_: ConfigureFn) -> Status {
    SUCCESS
}

unsafe extern "C" fn fake_status_name(_: Status) -> *const c_char {
    c"FAKE".as_ptr()
}

unsafe extern "C" fn fake_query(v: u32, cb: AgentsCb, _: usize, out: *mut c_void) -> Status {
    let (status, agents) = {
        let f = state();
        (f.query, f.agents.clone())
    };
    if status != SUCCESS {
        return status;
    }
    let mut bufs = vec![[0u64; AGENT_SIZE / 8]; agents.len()];
    for (b, (gpu, xcc, loc, dom)) in bufs.iter_mut().zip(&agents) {
        let p = b.as_mut_ptr() as *mut u8;
        unsafe {
            (p.add(AGENT_ID) as *mut u64).write(7);
            (p.add(AGENT_TYPE) as *mut u32).write(if *gpu { AGENT_TYPE_GPU } else { 1 });
            (p.add(AGENT_NUM_XCC) as *mut u32).write(*xcc);
            (p.add(AGENT_LOCATION_ID) as *mut u32).write(*loc);
            (p.add(AGENT_DOMAIN) as *mut u32).write(*dom);
        }
    }
    let ptrs: Vec<*const c_void> = bufs.iter().map(|b| b.as_ptr() as *const c_void).collect();
    cb(v, ptrs.as_ptr(), ptrs.len(), out)
}

unsafe extern "C" fn fake_context(out: *mut u64) -> Status {
    unsafe { *out = 11 };
    state().context
}

unsafe extern "C" fn fake_buffer(
    _: u64,
    _: usize,
    _: usize,
    _: u32,
    _: BufferCb,
    _: *mut c_void,
    out: *mut u64,
) -> Status {
    unsafe { *out = 12 };
    call("rocprofiler_create_buffer")
}

unsafe extern "C" fn fake_thread(out: *mut u64) -> Status {
    unsafe { *out = 13 };
    call("rocprofiler_create_callback_thread")
}

unsafe extern "C" fn fake_two(_: u64, _: u64) -> Status {
    call("rocprofiler_assign_callback_thread")
}

unsafe extern "C" fn fake_configure(
    _: u64,
    _: u64,
    _: u64,
    _: DeviceCountingCb,
    _: *mut c_void,
) -> Status {
    call("rocprofiler_configure_device_counting_service")
}

unsafe extern "C" fn fake_iterate(agent: u64, cb: CountersCb, out: *mut c_void) -> Status {
    let status = state().iterate;
    if status != SUCCESS {
        return status;
    }
    let ids = [1u64, 2];
    cb(agent, ids.as_ptr(), ids.len(), out)
}

unsafe extern "C" fn fake_info(_: u64, _: u32, buf: *mut c_void) -> Status {
    let p = buf as *mut u8;
    unsafe {
        (p.add(COUNTER_INFO_NAME) as *mut *const c_char).write(c"GRBM_COUNT".as_ptr());
        (p.add(COUNTER_INFO_INSTANCES) as *mut u64).write(4);
    }
    call("rocprofiler_query_counter_info")
}

unsafe extern "C" fn fake_config(_: u64, _: *const u64, _: usize, _: *mut u64) -> Status {
    SUCCESS
}

unsafe extern "C" fn fake_start(_: u64) -> Status {
    let mut f = state();
    f.starts += 1;
    SET_STATUS.store(f.set, Ordering::SeqCst);
    f.start
}

unsafe extern "C" fn fake_stop(_: u64) -> Status {
    let mut f = state();
    f.stops += 1;
    f.stop
}

unsafe extern "C" fn fake_sample(
    _: u64,
    _: u64,
    _: u32,
    out: *mut Record,
    n: *mut usize,
) -> Status {
    let f = state();
    if f.sample != SUCCESS {
        return f.sample;
    }
    for i in 0..f.count {
        unsafe {
            *out.add(i) = Record {
                id: i as u64,
                counter_value: (i + 1) as f64,
                rest: [0; 3],
            }
        };
    }
    unsafe { *n = f.count };
    SUCCESS
}

unsafe extern "C" fn fake_record_id(record: u64, out: *mut u64) -> Status {
    unsafe { *out = record / 2 };
    state().id_status
}

/// An SDK whose calls answer from `FAKE`, two records to a counter ID.
pub(in crate::collect::amd::rocprof) fn fake_sdk() -> &'static Sdk {
    Box::leak(Box::new(Sdk {
        force_configure: fake_force,
        status_name: fake_status_name,
        query_agents: fake_query,
        create_context: fake_context,
        create_buffer: fake_buffer,
        create_callback_thread: fake_thread,
        assign_callback_thread: fake_two,
        configure_device_counting: fake_configure,
        iterate_counters: fake_iterate,
        counter_info: fake_info,
        create_config: fake_config,
        start_context: fake_start,
        stop_context: fake_stop,
        sample: fake_sample,
        record_counter_id: fake_record_id,
    }))
}

fn tool() -> Mutex<Tool> {
    Mutex::new(Tool {
        want_domain: 0,
        want_location: 0x100,
        want_bus: "0000:01:00.0".into(),
        agent: None,
        ctx: 0,
        error: None,
    })
}

#[test]
fn the_tool_finds_its_gpu_and_makes_a_context() {
    let _g = fake();
    state().agents = vec![
        (false, 8, 0x100, 0),
        (true, 8, 0x200, 0),
        (true, 8, 0x100, 0),
    ];
    let t = tool();
    init_tool(fake_sdk(), &t).unwrap();
    let t = t.lock().unwrap();
    assert_eq!((t.agent, t.ctx), (Some(7), 11));
}

#[test]
fn a_gpu_with_no_agent_is_named() {
    let _g = fake();
    state().agents = vec![(true, 8, 0x200, 0)];
    let e = init_tool(fake_sdk(), &tool()).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler-sdk has no GPU agent for 0000:01:00.0");
}

#[test]
fn an_agent_that_is_not_8_xcds_is_refused() {
    let _g = fake();
    state().agents = vec![(true, 4, 0x100, 0)];
    let e = init_tool(fake_sdk(), &tool()).unwrap_err().to_string();
    assert_eq!(e, "MI300X device has 4 XCD; table: 8 (SPX)");
}

#[test]
fn an_mi300x_in_cpx_mode_is_refused() {
    let _g = fake();
    state().agents = vec![(true, 1, 0x100, 0)];
    let e = init_tool(fake_sdk(), &tool()).unwrap_err().to_string();
    assert_eq!(e, "MI300X device has 1 XCD; table: 8 (SPX)");
}

#[test]
fn a_failed_agent_query_is_named() {
    let _g = fake();
    state().query = 1;
    let e = init_tool(fake_sdk(), &tool()).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_query_available_agents: FAKE (1)");
}

#[test]
fn a_failed_context_is_named() {
    let _g = fake();
    state().agents = vec![(true, 8, 0x100, 0)];
    state().context = 5;
    let e = init_tool(fake_sdk(), &tool()).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_create_context: FAKE (5)");
}

const SETUP_CALLS: [&str; 4] = [
    "rocprofiler_create_buffer",
    "rocprofiler_create_callback_thread",
    "rocprofiler_assign_callback_thread",
    "rocprofiler_configure_device_counting_service",
];

#[test]
fn each_failing_setup_call_is_named_and_the_calls_after_it_do_not_run() {
    for (i, failing) in SETUP_CALLS.iter().enumerate() {
        let _g = fake();
        state().agents = vec![(true, 8, 0x100, 0)];
        state().fail = failing;
        let t = tool();
        let e = init_tool(fake_sdk(), &t).unwrap_err().to_string();
        assert_eq!(e, format!("{failing}: FAKE ({FAILED})"));
        assert_eq!(state().calls, SETUP_CALLS[..=i], "after {failing}");
        assert!(t.lock().unwrap().agent.is_none(), "{failing}");
    }
}

#[test]
fn a_failed_counter_info_query_is_named_and_the_rest_are_not_asked() {
    let _g = fake();
    state().fail = "rocprofiler_query_counter_info";
    let e = supported(fake_sdk(), 7).unwrap_err().to_string();
    assert_eq!(
        e,
        format!("rocprofiler_query_counter_info: FAKE ({FAILED})")
    );
    assert_eq!(state().calls, ["rocprofiler_query_counter_info"]);
}

#[test]
fn the_supported_counters_come_with_their_instances() {
    let _g = fake();
    let got = supported(fake_sdk(), 7).unwrap();
    assert_eq!(
        got,
        vec![
            ("GRBM_COUNT".to_string(), 1, 4),
            ("GRBM_COUNT".to_string(), 2, 4)
        ]
    );
    state().iterate = 2;
    let e = supported(fake_sdk(), 7).unwrap_err().to_string();
    assert_eq!(e, "rocprofiler_iterate_agent_supported_counters: FAKE (2)");
}
