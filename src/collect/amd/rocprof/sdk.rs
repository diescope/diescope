//! Loading rocprofiler-sdk and HSA, and registering the tool that sets up device counting.

use super::super::units::XCDS;
use anyhow::{bail, Context, Result};
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

type Status = u32;
pub(super) const SUCCESS: Status = 0;
pub(super) const ERROR_HSA_NOT_LOADED: Status = 22;
const AGENT_INFO_VERSION_0: u32 = 1;
const AGENT_TYPE_GPU: u32 = 2;
const COUNTER_INFO_VERSION_1: u32 = 2;
pub(super) const COUNTER_FLAG_NONE: u32 = 0;
const BUFFER_POLICY_LOSSLESS: u32 = 2;

// rocprofiler_agent_v0_t: 312 bytes; the fields read here, by offset.
const AGENT_SIZE: usize = 312;
const AGENT_ID: usize = 8;
const AGENT_TYPE: usize = 16;
const AGENT_NUM_XCC: usize = 68;
const AGENT_LOCATION_ID: usize = 108;
const AGENT_DOMAIN: usize = 112;
const COUNTER_INFO_SIZE: usize = 88;
const COUNTER_INFO_NAME: usize = 16;
const COUNTER_INFO_INSTANCES: usize = 72;

/// A `rocprofiler_counter_info_v1_t`'s bytes, aligned as its pointers and u64s need.
#[repr(C, align(8))]
struct InfoBuf([u8; COUNTER_INFO_SIZE]);

/// `rocprofiler_counter_record_t`: 40 bytes, the instance ID and the value first.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Record {
    pub(super) id: u64,
    pub(super) counter_value: f64,
    pub(super) rest: [u64; 3],
}

/// `rocprofiler_tool_configure_result_t`.
#[repr(C)]
struct ConfigureResult {
    size: usize,
    initialize: extern "C" fn(*const c_void, *mut c_void) -> i32,
    finalize: extern "C" fn(*mut c_void),
    tool_data: *mut c_void,
}

const _: () = {
    assert!(std::mem::size_of::<Record>() == 40);
    assert!(std::mem::size_of::<ConfigureResult>() == 32);
};

// Handles are structs of one u64, which the C ABI passes as a u64.
type ConfigureFn = extern "C" fn(u32, *const c_char, u32, *mut c_void) -> *mut ConfigureResult;
type AgentsCb = extern "C" fn(u32, *const *const c_void, usize, *mut c_void) -> Status;
type CountersCb = extern "C" fn(u64, *const u64, usize, *mut c_void) -> Status;
type SetConfig = extern "C" fn(u64, u64) -> Status;
type DeviceCountingCb = extern "C" fn(u64, u64, SetConfig, *mut c_void);
type BufferCb = extern "C" fn(u64, u64, *mut *mut c_void, usize, *mut c_void, u64);

/// The SDK's functions, from the loaded library.
pub(super) struct Sdk {
    force_configure: unsafe extern "C" fn(ConfigureFn) -> Status,
    status_name: unsafe extern "C" fn(Status) -> *const c_char,
    query_agents: unsafe extern "C" fn(u32, AgentsCb, usize, *mut c_void) -> Status,
    create_context: unsafe extern "C" fn(*mut u64) -> Status,
    create_buffer:
        unsafe extern "C" fn(u64, usize, usize, u32, BufferCb, *mut c_void, *mut u64) -> Status,
    create_callback_thread: unsafe extern "C" fn(*mut u64) -> Status,
    assign_callback_thread: unsafe extern "C" fn(u64, u64) -> Status,
    configure_device_counting:
        unsafe extern "C" fn(u64, u64, u64, DeviceCountingCb, *mut c_void) -> Status,
    iterate_counters: unsafe extern "C" fn(u64, CountersCb, *mut c_void) -> Status,
    counter_info: unsafe extern "C" fn(u64, u32, *mut c_void) -> Status,
    pub(super) create_config: unsafe extern "C" fn(u64, *const u64, usize, *mut u64) -> Status,
    pub(super) start_context: unsafe extern "C" fn(u64) -> Status,
    pub(super) stop_context: unsafe extern "C" fn(u64) -> Status,
    pub(super) sample: unsafe extern "C" fn(u64, u64, u32, *mut Record, *mut usize) -> Status,
    pub(super) record_counter_id: unsafe extern "C" fn(u64, *mut u64) -> Status,
}

static SDK: OnceLock<Sdk> = OnceLock::new();

/// What the tool's callbacks set up, during `hsa_init`.
struct Tool {
    /// The GPU's PCI domain and location (bus << 8 | device << 3 | function), as HSA
    /// gives them, and its bus ID, for messages.
    want_domain: u32,
    want_location: u32,
    want_bus: String,
    agent: Option<u64>,
    ctx: u64,
    error: Option<String>,
}

static TOOL: Mutex<Tool> = Mutex::new(Tool {
    want_domain: 0,
    want_location: 0,
    want_bus: String::new(),
    agent: None,
    ctx: 0,
    error: None,
});
/// The counter config handed over at each `start_context`; 0 before it's built.
pub(super) static CONFIG: AtomicU64 = AtomicU64::new(0);
/// What setting the config answered at the last `start_context`.
pub(super) static SET_STATUS: AtomicU32 = AtomicU32::new(0);

pub(super) fn sdk() -> &'static Sdk {
    SDK.get().expect("rocprofiler-sdk loaded")
}

fn name(sdk: &Sdk, s: Status) -> String {
    let p = unsafe { (sdk.status_name)(s) };
    if p.is_null() {
        format!("status {s}")
    } else {
        format!("{} ({s})", unsafe { CStr::from_ptr(p) }.to_string_lossy())
    }
}

pub(super) fn check(sdk: &Sdk, s: Status, what: &str) -> Result<()> {
    if s != SUCCESS {
        bail!("{what}: {}", name(sdk, s));
    }
    Ok(())
}

extern "C" fn configure(
    _version: u32,
    _runtime: *const c_char,
    _priority: u32,
    _client: *mut c_void,
) -> *mut ConfigureResult {
    Box::leak(Box::new(ConfigureResult {
        size: std::mem::size_of::<ConfigureResult>(),
        initialize: tool_init,
        finalize: tool_fini,
        tool_data: std::ptr::null_mut(),
    }))
}

extern "C" fn tool_fini(_: *mut c_void) {}

extern "C" fn no_records(_: u64, _: u64, _: *mut *mut c_void, _: usize, _: *mut c_void, _: u64) {}

extern "C" fn counting_cb(ctx: u64, _agent: u64, set: SetConfig, _: *mut c_void) {
    let cfg = CONFIG.load(Ordering::SeqCst);
    if cfg != 0 {
        SET_STATUS.store(set(ctx, cfg), Ordering::SeqCst);
    }
}

/// The fields of `rocprofiler_agent_v0_t` used here.
struct Agent {
    id: u64,
    gpu: bool,
    xcc: u32,
    location: u32,
    domain: u32,
}

extern "C" fn agents_cb(
    ver: u32,
    agents: *const *const c_void,
    n: usize,
    out: *mut c_void,
) -> Status {
    if ver != AGENT_INFO_VERSION_0 {
        return 1;
    }
    let out = unsafe { &mut *(out as *mut Vec<Agent>) };
    for i in 0..n {
        unsafe {
            let a = *agents.add(i) as *const u8;
            out.push(Agent {
                id: (a.add(AGENT_ID) as *const u64).read_unaligned(),
                gpu: (a.add(AGENT_TYPE) as *const u32).read_unaligned() == AGENT_TYPE_GPU,
                xcc: (a.add(AGENT_NUM_XCC) as *const u32).read_unaligned(),
                location: (a.add(AGENT_LOCATION_ID) as *const u32).read_unaligned(),
                domain: (a.add(AGENT_DOMAIN) as *const u32).read_unaligned(),
            });
        }
    }
    SUCCESS
}

extern "C" fn tool_init(_fini: *const c_void, _: *mut c_void) -> i32 {
    match init_tool(sdk(), &TOOL) {
        Ok(()) => 0,
        Err(e) => {
            TOOL.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .error = Some(format!("{e:#}"));
            -1
        }
    }
}

/// The tool's setup, while HSA starts: find the GPU, make a context, and register the
/// device counting service on it.
fn init_tool(s: &Sdk, tool: &Mutex<Tool>) -> Result<()> {
    let mut agents: Vec<Agent> = Vec::new();
    check(
        s,
        unsafe {
            (s.query_agents)(
                AGENT_INFO_VERSION_0,
                agents_cb,
                AGENT_SIZE,
                &raw mut agents as *mut c_void,
            )
        },
        "rocprofiler_query_available_agents",
    )?;
    let mut tool = tool
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(found) = agents
        .iter()
        .find(|a| a.gpu && a.location == tool.want_location && a.domain == tool.want_domain)
    else {
        let pin = if std::env::var_os("ROCR_VISIBLE_DEVICES").is_some() {
            " (ROCR_VISIBLE_DEVICES was set to this GPU's HSA ID; an ID HSA doesn't \
             recognize hides every GPU)"
        } else {
            ""
        };
        bail!(
            "rocprofiler-sdk has no GPU agent for {}{pin}",
            tool.want_bus
        );
    };
    if f64::from(found.xcc) != XCDS {
        bail!("MI300X device has {} XCD; table: {} (SPX)", found.xcc, XCDS);
    }
    let agent = found.id;
    let mut ctx = 0u64;
    check(
        s,
        unsafe { (s.create_context)(&raw mut ctx) },
        "rocprofiler_create_context",
    )?;
    let mut buf = 0u64;
    check(
        s,
        unsafe {
            (s.create_buffer)(
                ctx,
                4096,
                2048,
                BUFFER_POLICY_LOSSLESS,
                no_records,
                std::ptr::null_mut(),
                &raw mut buf,
            )
        },
        "rocprofiler_create_buffer",
    )?;
    let mut thread = 0u64;
    check(
        s,
        unsafe { (s.create_callback_thread)(&raw mut thread) },
        "rocprofiler_create_callback_thread",
    )?;
    check(
        s,
        unsafe { (s.assign_callback_thread)(buf, thread) },
        "rocprofiler_assign_callback_thread",
    )?;
    check(
        s,
        unsafe {
            (s.configure_device_counting)(ctx, buf, agent, counting_cb, std::ptr::null_mut())
        },
        "rocprofiler_configure_device_counting_service",
    )?;
    tool.agent = Some(agent);
    tool.ctx = ctx;
    Ok(())
}

extern "C" fn counters_cb(_agent: u64, ids: *const u64, n: usize, out: *mut c_void) -> Status {
    unsafe {
        let out = &mut *(out as *mut Vec<u64>);
        out.extend_from_slice(std::slice::from_raw_parts(ids, n));
    }
    SUCCESS
}

/// The agent's counters by name: ID and instances per read.
pub(super) fn supported(s: &Sdk, agent: u64) -> Result<Vec<(String, u64, u64)>> {
    let mut ids: Vec<u64> = Vec::new();
    check(
        s,
        unsafe { (s.iterate_counters)(agent, counters_cb, &raw mut ids as *mut c_void) },
        "rocprofiler_iterate_agent_supported_counters",
    )?;
    let mut out = Vec::new();
    for id in ids {
        let mut info = InfoBuf([0u8; COUNTER_INFO_SIZE]);
        info.0[..8].copy_from_slice(&(COUNTER_INFO_SIZE as u64).to_ne_bytes());
        check(
            s,
            unsafe {
                (s.counter_info)(
                    id,
                    COUNTER_INFO_VERSION_1,
                    info.0.as_mut_ptr() as *mut c_void,
                )
            },
            "rocprofiler_query_counter_info",
        )?;
        let name = unsafe {
            let p =
                (info.0.as_ptr().add(COUNTER_INFO_NAME) as *const *const c_char).read_unaligned();
            if p.is_null() {
                continue;
            }
            CStr::from_ptr(p).to_string_lossy().into_owned()
        };
        let mut n = [0u8; 8];
        n.copy_from_slice(&info.0[COUNTER_INFO_INSTANCES..COUNTER_INFO_INSTANCES + 8]);
        out.push((name, id, u64::from_ne_bytes(n)));
    }
    Ok(out)
}

/// The libraries ROCm installs, by soname, then in ROCm's default prefix.
const SDK_NAMES: &[&str] = &[
    "librocprofiler-sdk.so.1",
    "/opt/rocm/lib/librocprofiler-sdk.so.1",
];
const HSA_NAMES: &[&str] = &[
    "libhsa-runtime64.so.1",
    "/opt/rocm/lib/libhsa-runtime64.so.1",
];

/// The rocprofiler-sdk versions whose struct layouts were checked on a running MI300X:
/// 1.1.0 (ROCm 7.2.4). The recorded 1.1.0 layout is in `amd/testdata/rocprof-abi.txt`, and
/// a test checks this file's constants against it. The recorded MI300X counter runs all
/// used 1.1.0 and no other version.
/// Matched exactly, patch included.
const TESTED_VERSIONS: &[(u32, u32, u32)] = &[(1, 1, 0)];

/// Refuses a rocprofiler-sdk version whose layouts weren't checked.
fn check_version(v: (u32, u32, u32)) -> Result<()> {
    if TESTED_VERSIONS.contains(&v) {
        return Ok(());
    }
    let tested: Vec<String> = TESTED_VERSIONS
        .iter()
        .map(|(a, b, c)| format!("{a}.{b}.{c}"))
        .collect();
    bail!(
        "rocprofiler-sdk {}.{}.{} isn't supported; checked: {}",
        v.0,
        v.1,
        v.2,
        tested.join(", ")
    )
}

fn open_lib(names: &[&str]) -> Result<&'static libloading::Library> {
    for n in names {
        if let Ok(l) = unsafe { libloading::Library::new(*n) } {
            return Ok(Box::leak(Box::new(l)));
        }
    }
    bail!("{} not found", names[0])
}

type GetVersion = unsafe extern "C" fn(*mut u32, *mut u32, *mut u32) -> Status;

/// Resolves one symbol as the function type `F`.
///
/// # Safety
/// `F` must be the C signature of the function `lookup` finds under `name`.
unsafe fn sym<F: Copy>(lookup: &dyn Fn(&[u8]) -> Result<*mut c_void>, name: &[u8]) -> Result<F> {
    const { assert!(std::mem::size_of::<F>() == std::mem::size_of::<*mut c_void>()) };
    let p = lookup(name)?;
    Ok(unsafe { std::mem::transmute_copy(&p) })
}

/// Resolves the SDK through `lookup`: its version first, refused before any other symbol
/// is looked up, since an untested release may have dropped or changed them.
fn load_sdk(lookup: &dyn Fn(&[u8]) -> Result<*mut c_void>) -> Result<(Sdk, (u32, u32, u32))> {
    let get_version: GetVersion = unsafe { sym(lookup, b"rocprofiler_get_version")? };
    let (mut major, mut minor, mut patch) = (0u32, 0u32, 0u32);
    let status = unsafe { get_version(&raw mut major, &raw mut minor, &raw mut patch) };
    if status != SUCCESS {
        bail!("rocprofiler_get_version failed with status {status}");
    }
    let version = (major, minor, patch);
    check_version(version)?;
    let s = unsafe {
        Sdk {
            force_configure: sym(lookup, b"rocprofiler_force_configure")?,
            status_name: sym(lookup, b"rocprofiler_get_status_name")?,
            query_agents: sym(lookup, b"rocprofiler_query_available_agents")?,
            create_context: sym(lookup, b"rocprofiler_create_context")?,
            create_buffer: sym(lookup, b"rocprofiler_create_buffer")?,
            create_callback_thread: sym(lookup, b"rocprofiler_create_callback_thread")?,
            assign_callback_thread: sym(lookup, b"rocprofiler_assign_callback_thread")?,
            configure_device_counting: sym(
                lookup,
                b"rocprofiler_configure_device_counting_service",
            )?,
            iterate_counters: sym(lookup, b"rocprofiler_iterate_agent_supported_counters")?,
            counter_info: sym(lookup, b"rocprofiler_query_counter_info")?,
            create_config: sym(lookup, b"rocprofiler_create_counter_config")?,
            start_context: sym(lookup, b"rocprofiler_start_context")?,
            stop_context: sym(lookup, b"rocprofiler_stop_context")?,
            sample: sym(lookup, b"rocprofiler_sample_device_counting_service")?,
            record_counter_id: sym(lookup, b"rocprofiler_query_record_counter_id")?,
        }
    };
    Ok((s, version))
}

/// The SDK's version as a run would accept it: the library found and the version gate
/// passed, with no tool registered and HSA not started.
pub(crate) fn probe() -> Result<String> {
    let lib = open_lib(SDK_NAMES)?;
    let (_, (major, minor, patch)) = load_sdk(&|name| {
        // SAFETY: only the address is read; the library is leaked.
        Ok(unsafe {
            *lib.get::<*mut c_void>(name)
                .map_err(crate::collect::load_error)?
        })
    })?;
    Ok(format!("{major}.{minor}.{patch}"))
}

/// Loads the SDK, registers the tool, and starts HSA, for the GPU at PCI `location`.
/// Once per process.
pub(super) fn load(domain: u32, location: u32, bus_id: &str) -> Result<(u64, u64, String)> {
    let sdk_lib = open_lib(SDK_NAMES)?;
    let (s, (major, minor, patch)) = load_sdk(&|name| {
        Ok(unsafe {
            *sdk_lib
                .get::<*mut c_void>(name)
                .map_err(crate::collect::load_error)?
        })
    })?;
    let version = format!("{major}.{minor}.{patch}");
    let hsa_init: unsafe extern "C" fn() -> u32 = *unsafe {
        open_lib(HSA_NAMES)?
            .get(b"hsa_init")
            .map_err(crate::collect::load_error)?
    };
    if SDK.set(s).is_err() {
        bail!("rocprofiler-sdk takes one tool a process, and this one has it already");
    }
    {
        let mut t = TOOL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (t.want_domain, t.want_location) = (domain, location);
        t.want_bus = bus_id.to_string();
    }
    let s = sdk();
    // The SDK needs force_configure before hsa_init.
    check(
        s,
        unsafe { (s.force_configure)(configure) },
        "rocprofiler_force_configure",
    )?;
    let hsa = unsafe { hsa_init() };
    if hsa != 0 {
        bail!("hsa_init failed with status {hsa:#x}");
    }
    let tool = TOOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(e) = &tool.error {
        bail!("{e}");
    }
    let agent = tool
        .agent
        .context("rocprofiler-sdk didn't start the tool")?;
    Ok((agent, tool.ctx, version))
}

#[cfg(test)]
pub(super) mod tests;
