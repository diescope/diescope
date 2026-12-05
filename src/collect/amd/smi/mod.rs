//! amd-smi as a device source: identity and polled GPU-Util.
//!
//! `libamd_smi` loads at runtime, so one binary runs on machines without ROCm. The
//! structs have the layout amdsmi.h gives them in `libamd_smi` 25 and 26 (ROCm 6.4 and
//! 7.x); older libraries lay out `amdsmi_asic_info_t` differently, so the version is
//! checked before amd-smi is initialized and the sizes are asserted below.

mod convert;
mod device;
mod hbm;
// The calibrate rig reads the heat; nothing calls it yet.
#[allow(dead_code)]
pub(crate) mod heat;

use super::sym;
use anyhow::{bail, Result};
use convert::{arch_name, bus_id, text};
use std::ffi::{c_char, c_void, CStr};
use std::sync::Mutex;

pub(crate) use device::AmdSmiDevice;
pub(crate) use hbm::{accumulated, endpoint, hbm_reader, HbmMiss, HbmReader, HbmSource};

type Handle = *mut c_void;
type Status = u32;
const SUCCESS: Status = 0;
/// No amdgpu driver, so no AMD GPU to read.
const DRIVER_NOT_LOADED: Status = 34;
/// What libraries before 25 answer `amdsmi_get_lib_version` with before `amdsmi_init`.
const NOT_INIT: Status = 32;
const INIT_AMD_GPUS: u64 = 1 << 1;
/// amd-smi's "not available" for a 32-bit percent.
const NA_PERCENT: u32 = 0xFFFF;

#[repr(C)]
struct EngineUsage {
    gfx_activity: u32,
    umc_activity: u32,
    _mm_activity: u32,
    _reserved: [u32; 13],
}

#[repr(C)]
struct AsicInfo {
    market_name: [c_char; 256],
    _vendor_id: u32,
    _vendor_name: [c_char; 256],
    _subvendor_id: u32,
    device_id: u64,
    _rev_id: u32,
    _asic_serial: [c_char; 256],
    _oam_id: u32,
    num_of_compute_units: u32,
    gfx_version: u64,
    _subsystem_id: u32,
    _reserved: [u32; 21],
}

#[repr(C)]
struct DriverInfo {
    driver_version: [c_char; 256],
    _driver_date: [c_char; 256],
    _driver_name: [c_char; 256],
}

/// `amdsmi_version_t`: `{year, major, minor, release, build}` through library 25, and
/// `{major, minor, release, build}` from 26. Both are 24 bytes with `build` at 16.
#[repr(C)]
struct Version {
    year_or_major: u32,
    words: [u32; 3],
    _build: *const c_char,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<EngineUsage>() == 64);
    assert!(size_of::<AsicInfo>() == 896);
    assert!(offset_of!(AsicInfo, device_id) == 520);
    assert!(offset_of!(AsicInfo, num_of_compute_units) == 792);
    assert!(offset_of!(AsicInfo, gfx_version) == 800);
    assert!(size_of::<DriverInfo>() == 768);
    assert!(size_of::<Version>() == 24);
    assert!(offset_of!(Version, _build) == 16);
};

type InitFn = unsafe extern "C" fn(u64) -> Status;
type ShutDownFn = unsafe extern "C" fn() -> Status;
type VersionFn = unsafe extern "C" fn(*mut Version) -> Status;
type TempFn = unsafe extern "C" fn(Handle, u32, u32, *mut i64) -> Status;
type StatusTextFn = unsafe extern "C" fn(Status, *mut *const c_char) -> Status;
type SocketsFn = unsafe extern "C" fn(*mut u32, *mut Handle) -> Status;
type ProcessorsFn = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> Status;
type BdfFn = unsafe extern "C" fn(Handle, *mut u64) -> Status;
type AsicFn = unsafe extern "C" fn(Handle, *mut AsicInfo) -> Status;
type DriverFn = unsafe extern "C" fn(Handle, *mut DriverInfo) -> Status;
type ActivityFn = unsafe extern "C" fn(Handle, *mut EngineUsage) -> Status;
type MetricsFn = unsafe extern "C" fn(Handle, *mut c_void) -> Status;

/// The HBM accumulator fields of `amdsmi_gpu_metrics_t` in `libamd_smi` 26.2: the struct
/// is 4544 bytes in 26.0 through 26.2.2, from compiling against each amdsmi.h. It changes
/// in other versions, so it is read only where `METRICS_TESTED` says. The buffer is
/// larger than the struct, so a 26.x that grew it can't write past it.
const METRICS_BUFFER: usize = 8192;
/// `mem_activity_acc`, u32: HBM percent summed once per accumulator tick.
const METRICS_MEM_ACC: usize = 84;
/// `accumulation_counter`, u64: accumulator ticks (1 ms on MI300X).
const METRICS_ACC_COUNTER: usize = 424;
/// The `libamd_smi` (major, minor) whose accumulator offsets were checked on an MI300X:
/// 26.2, from 26.2.2. Matched on minor, since a patch release keeps a struct's layout.
const METRICS_TESTED: &[(u32, u32)] = &[(26, 2)];

/// Whether the accumulator offsets were checked on this library version.
fn metrics_layout_tested(version: (u32, u32, u32)) -> bool {
    METRICS_TESTED.contains(&(version.0, version.1))
}

/// `libamd_smi`, initialized for AMD GPUs, with the functions used here. Once published
/// in `SMI` it is never shut down, as NVML isn't.
pub(crate) struct Smi {
    /// Kept so the library stays loaded; tests have none.
    _lib: Option<libloading::Library>,
    init: InitFn,
    shut_down: ShutDownFn,
    status_text: StatusTextFn,
    sockets: SocketsFn,
    processors: ProcessorsFn,
    bdf: BdfFn,
    asic: AsicFn,
    driver: DriverFn,
    activity: ActivityFn,
    /// `amdsmi_get_gpu_metrics_info`, when the library has it.
    metrics: Option<MetricsFn>,
    /// `amdsmi_get_temp_metric`, when the library has it.
    temp: Option<TempFn>,
    /// The loaded library's version, for the report.
    lib_version: (u32, u32, u32),
    /// Held across every call into amd-smi, which doesn't document its calls as safe
    /// from several threads at once.
    calls: Mutex<()>,
    /// The GPUs amd-smi lists, by PCI location, in bus order: `amd-smi list`'s order,
    /// and the index `--device` takes.
    gpus: Vec<(u64, Handle)>,
}

// SAFETY: handles stay valid once published; calls hold `calls`.
unsafe impl Send for Smi {}
unsafe impl Sync for Smi {}

/// Loaded on first use and the outcome kept, so amd-smi is initialized at most once.
/// `Ok(None)` means no AMD GPU to read: no `libamd_smi`, or no amdgpu driver.
static SMI: Mutex<Option<Result<Option<&'static Smi>, String>>> = Mutex::new(None);

/// The names ROCm installs `libamd_smi` under, the versions this file matches first.
const LIB_NAMES: &[&str] = &[
    "libamd_smi.so.26",
    "libamd_smi.so.25",
    "/opt/rocm/lib/libamd_smi.so.26",
    "/opt/rocm/lib/libamd_smi.so.25",
    "libamd_smi.so",
    "/opt/rocm/lib/libamd_smi.so",
];

/// `(major, minor, release)` from either layout of `amdsmi_version_t`: no year was 26 or
/// more while the year was there, so 26 and up means the layout without one.
fn lib_version(v: &Version) -> (u32, u32, u32) {
    match v.year_or_major {
        major @ 26.. => (major, v.words[0], v.words[1]),
        _year => (v.words[0], v.words[1], v.words[2]),
    }
}

/// Whether this file's layouts fit `libamd_smi` `major`. In ROCm 6.2 and 6.3
/// `amdsmi_asic_info_t` is smaller, so its CU count would read 0.
fn supported_major(major: u32) -> bool {
    matches!(major, 25 | 26)
}

/// amd-smi for the life of the process. `Ok(None)` when there's no AMD GPU to read.
pub(crate) fn smi() -> Result<Option<&'static Smi>> {
    let mut slot = SMI
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let outcome = slot.get_or_insert_with(|| {
        let Some(lib) = LIB_NAMES.iter().find_map(|name| {
            // SAFETY: library initializers have no preconditions.
            unsafe { libloading::Library::new(*name) }.ok()
        }) else {
            return Ok(None);
        };
        match Smi::open(lib) {
            Ok(s) => Ok(s.map(|s| &*Box::leak(Box::new(s)))),
            Err(e) => Err(format!("{e:#}")),
        }
    });
    outcome.clone().map_err(anyhow::Error::msg)
}

/// Refuses a library whose structs this file doesn't match, before `amdsmi_init`:
/// libraries 25 and 26 answer without it, and older ones answer `NOT_INIT`. `text` is
/// the library's status-text function, once it is resolved.
fn check_version(version: VersionFn, text: Option<StatusTextFn>) -> Result<(u32, u32, u32)> {
    let mut v = Version {
        year_or_major: 0,
        words: [0; 3],
        _build: std::ptr::null(),
    };
    // SAFETY: amd-smi writes one 24-byte `amdsmi_version_t` to the local.
    match unsafe { version(&raw mut v) } {
        SUCCESS => {}
        NOT_INIT => bail!("libamd_smi is older than ROCm 6.4; checked: 25, 26"),
        status => bail!(failure(text, status, "amdsmi_get_lib_version")),
    }
    let version = lib_version(&v);
    if !supported_major(version.0) {
        bail!("libamd_smi {} isn't supported; checked: 25, 26", version.0);
    }
    Ok(version)
}

/// amd-smi's description of `status`, when `text` is there and has one.
fn describe(text: Option<StatusTextFn>, status: Status) -> Option<String> {
    let mut p: *const c_char = std::ptr::null();
    // SAFETY: amd-smi writes a pointer to a NUL-terminated string it owns.
    unsafe {
        let ok = text?(status, &raw mut p) == SUCCESS;
        (ok && !p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

/// "`what` failed", with amd-smi's description of `status` when it has one.
fn failure(text: Option<StatusTextFn>, status: Status, what: &str) -> String {
    match describe(text, status) {
        Some(name) => format!("{what} failed: {name} (amd-smi status {status})"),
        None => format!("{what} failed with amd-smi status {status}"),
    }
}

impl Smi {
    /// Resolves the library's version and refuses an unsupported one before looking up
    /// any other function, then initializes amd-smi and lists its GPUs. `Ok(None)` when
    /// the amdgpu driver isn't loaded.
    fn open(lib: libloading::Library) -> Result<Option<Self>> {
        let mut smi = Self::load(&|name| {
            // SAFETY: only the address is read; `lib` is kept in the result.
            Ok(unsafe {
                *lib.get::<*mut c_void>(name)
                    .map_err(crate::collect::load_error)?
            })
        })?;
        smi._lib = Some(lib);
        smi.start()
    }

    /// Resolves every function through `lookup`, the version first.
    fn load(lookup: &dyn Fn(&[u8]) -> Result<*mut c_void>) -> Result<Self> {
        // SAFETY: each type is amd-smi's C signature.
        unsafe {
            let version: VersionFn = sym(lookup, b"amdsmi_get_lib_version")?;
            let lib_version = check_version(version, None)?;
            Ok(Smi {
                init: sym(lookup, b"amdsmi_init")?,
                shut_down: sym(lookup, b"amdsmi_shut_down")?,
                status_text: sym(lookup, b"amdsmi_status_code_to_string")?,
                sockets: sym(lookup, b"amdsmi_get_socket_handles")?,
                processors: sym(lookup, b"amdsmi_get_processor_handles")?,
                bdf: sym(lookup, b"amdsmi_get_gpu_device_bdf")?,
                asic: sym(lookup, b"amdsmi_get_gpu_asic_info")?,
                driver: sym(lookup, b"amdsmi_get_gpu_driver_info")?,
                activity: sym(lookup, b"amdsmi_get_gpu_activity")?,
                metrics: sym(lookup, b"amdsmi_get_gpu_metrics_info").ok(),
                temp: sym(lookup, b"amdsmi_get_temp_metric").ok(),
                lib_version,
                _lib: None,
                calls: Mutex::new(()),
                gpus: Vec::new(),
            })
        }
    }

    /// Initializes amd-smi and lists its GPUs; shuts it down again if the listing fails.
    fn start(mut self) -> Result<Option<Self>> {
        // SAFETY: amdsmi_init takes flags and no pointers.
        match unsafe { (self.init)(INIT_AMD_GPUS) } {
            SUCCESS => {}
            DRIVER_NOT_LOADED => return Ok(None),
            status => bail!(self.failed(status, "amdsmi_init")),
        }
        if let Err(e) = self.list_gpus() {
            // SAFETY: amd-smi was initialized above; no handle outlives `self`.
            unsafe { (self.shut_down)() };
            return Err(e);
        }
        Ok(Some(self))
    }

    /// The loaded library's version as "major.minor.release", for reports.
    pub(crate) fn version_text(&self) -> String {
        let (major, minor, release) = self.lib_version;
        format!("{major}.{minor}.{release}")
    }

    /// How many GPUs amd-smi lists.
    pub(crate) fn gpu_count(&self) -> u32 {
        self.gpus.len() as u32
    }

    /// The handles `read` lists, given a count-only call first.
    fn handles(
        &self,
        what: &str,
        read: impl Fn(&mut u32, *mut Handle) -> Status,
    ) -> Result<Vec<Handle>> {
        let mut n = 0u32;
        self.check(read(&mut n, std::ptr::null_mut()), what)?;
        let mut out = vec![std::ptr::null_mut(); n as usize];
        self.check(read(&mut n, out.as_mut_ptr()), what)?;
        out.truncate(n as usize);
        Ok(out)
    }

    /// Lists the GPUs in bus order. One whose PCI location can't be read fails the
    /// listing: leaving it out would shift every later index.
    fn list_gpus(&mut self) -> Result<()> {
        // SAFETY: amd-smi writes at most the count given.
        let socks = self.handles("amdsmi_get_socket_handles", |n, p| unsafe {
            (self.sockets)(n, p)
        })?;
        let mut gpus = Vec::new();
        for sock in socks {
            let procs = self.handles("amdsmi_get_processor_handles", |n, p| unsafe {
                (self.processors)(sock, n, p)
            })?;
            for h in procs {
                let mut bdf = 0u64;
                // SAFETY: `h` is a handle amd-smi gave; it writes one u64.
                let status = unsafe { (self.bdf)(h, &raw mut bdf) };
                self.check(status, "amdsmi_get_gpu_device_bdf")?;
                gpus.push((bdf, h));
            }
        }
        gpus.sort_by_key(|(bdf, _)| *bdf);
        self.gpus = gpus;
        Ok(())
    }

    fn check(&self, status: Status, what: &str) -> Result<()> {
        if status != SUCCESS {
            bail!(self.failed(status, what));
        }
        Ok(())
    }

    fn failed(&self, status: Status, what: &str) -> String {
        failure(Some(self.status_text), status, what)
    }

    /// The identity and PCI device ID of the GPU at `bdf`, handle `h`.
    fn identity(&self, index: u32, bdf: u64, h: Handle) -> (crate::collect::Identity, Option<u64>) {
        let _calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `h` is amd-smi's handle; the out structs are zeroed locals.
        let (asic, driver) = unsafe {
            let mut a: AsicInfo = std::mem::zeroed();
            let mut d: DriverInfo = std::mem::zeroed();
            let asic = ((self.asic)(h, &raw mut a) == SUCCESS).then_some(a);
            let driver = ((self.driver)(h, &raw mut d) == SUCCESS).then(|| text(&d.driver_version));
            (asic, driver)
        };
        let ident = crate::collect::Identity {
            index,
            name: asic
                .as_ref()
                .map(|a| text(&a.market_name))
                .unwrap_or_default(),
            pci_bus_id: bus_id(bdf),
            driver: driver.filter(|d| !d.is_empty()),
            architecture: asic.as_ref().and_then(|a| arch_name(a.gfx_version)),
            compute_capability: None,
            memory_peak: None,
        };
        let id =
            asic.and_then(|a| (a.device_id != 0 && a.device_id != u64::MAX).then_some(a.device_id));
        (ident, id)
    }

    /// Whether the accumulator fields can be read here.
    fn metrics_layout_known(&self) -> bool {
        self.metrics.is_some() && metrics_layout_tested(self.lib_version)
    }

    /// amd-smi's name for `status`, or the number.
    fn status_name(&self, status: Status) -> String {
        describe(Some(self.status_text), status).unwrap_or_else(|| status.to_string())
    }

    /// The GPU's compute units, or `None` where amd-smi gives none.
    fn compute_units(&self, h: Handle) -> Option<u32> {
        let _calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `h` is amd-smi's handle; the out struct is a zeroed local.
        let mut a: AsicInfo = unsafe { std::mem::zeroed() };
        let ok = unsafe { (self.asic)(h, &raw mut a) } == SUCCESS;
        (ok && a.num_of_compute_units != 0).then_some(a.num_of_compute_units)
    }

    /// One GPU's `gfx_activity`, a percent, or `None` where amd-smi has none.
    fn gfx_activity(&self, h: Handle) -> Option<f64> {
        let _calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: `h` is a handle amd-smi gave; `calls` is held.
        let mut u: EngineUsage = unsafe { std::mem::zeroed() };
        let ok = unsafe { (self.activity)(h, &raw mut u) } == SUCCESS;
        ok.then(|| convert::percent(u.gfx_activity)).flatten()
    }
}

#[cfg(test)]
mod tests;
