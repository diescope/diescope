//! Reads IOReport and IORegistry through CoreFoundation, IOKit and libIOReport, loaded at
//! runtime. libIOReport is private and has no header: the declarations follow the
//! open-source tools that use it (macmon, asitop), and Apple can change them in any
//! release. macOS only.

use super::ioreport::{self, Interval};
use anyhow::{anyhow, bail, Context, Result};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;
use std::time::Instant;

type CfRef = *const c_void;
type CfMut = *mut c_void;

const CF_UTF8: u32 = 0x0800_0100;
const CF_SINT64: isize = 4;

/// The loaded libraries and the functions used here, kept for the life of the process.
/// Every call through these fields passes a live CoreFoundation or IOKit object of the
/// type the function takes (CF objects are owned by `Owned`, registry entries are
/// released once) and a NUL-terminated string or an in-bounds buffer where it takes one.
struct Lib {
    _libs: [libloading::Library; 3],
    string_create: unsafe extern "C" fn(CfRef, *const c_char, u32) -> CfRef,
    string_get: unsafe extern "C" fn(CfRef, *mut c_char, isize, u32) -> u8,
    release: unsafe extern "C" fn(CfRef),
    dict_get: unsafe extern "C" fn(CfRef, CfRef) -> CfRef,
    array_count: unsafe extern "C" fn(CfRef) -> isize,
    array_get: unsafe extern "C" fn(CfRef, isize) -> CfRef,
    type_of: unsafe extern "C" fn(CfRef) -> usize,
    data_type: unsafe extern "C" fn() -> usize,
    data_len: unsafe extern "C" fn(CfRef) -> isize,
    data_ptr: unsafe extern "C" fn(CfRef) -> *const u8,
    number_type: unsafe extern "C" fn() -> usize,
    number_get: unsafe extern "C" fn(CfRef, isize, *mut c_void) -> u8,
    service_matching: unsafe extern "C" fn(*const c_char) -> CfMut,
    service_by_name: unsafe extern "C" fn(*const c_char) -> CfMut,
    matching_service: unsafe extern "C" fn(u32, CfMut) -> u32,
    entry_property: unsafe extern "C" fn(u32, CfRef, CfRef, u32) -> CfRef,
    object_class: unsafe extern "C" fn(u32, *mut c_char) -> c_int,
    object_release: unsafe extern "C" fn(u32) -> c_int,
    copy_channels: unsafe extern "C" fn(CfRef, CfRef, u64, u64, u64) -> CfMut,
    merge_channels: unsafe extern "C" fn(CfMut, CfMut, CfRef),
    subscribe: unsafe extern "C" fn(CfRef, CfMut, *mut CfMut, u64, CfRef) -> CfRef,
    samples: unsafe extern "C" fn(CfRef, CfMut, CfRef) -> CfRef,
    samples_delta: unsafe extern "C" fn(CfRef, CfRef, CfRef) -> CfRef,
    channel_group: unsafe extern "C" fn(CfRef) -> CfRef,
    channel_name: unsafe extern "C" fn(CfRef) -> CfRef,
    unit_label: unsafe extern "C" fn(CfRef) -> CfRef,
    state_count: unsafe extern "C" fn(CfRef) -> i32,
    state_residency: unsafe extern "C" fn(CfRef, i32) -> i64,
    simple_value: unsafe extern "C" fn(CfRef, i32) -> i64,
}

static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();

fn lib() -> Result<&'static Lib> {
    LIB.get_or_init(|| load().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow!("{e}"))
}

fn load() -> Result<Lib> {
    let open = |path: &str| {
        // SAFETY: Apple's system libraries; loading runs their initializers.
        unsafe { libloading::Library::new(path) }.with_context(|| format!("couldn't load {path}"))
    };
    let cf = open("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")?;
    let iokit = open("/System/Library/Frameworks/IOKit.framework/IOKit")?;
    let ioreport = open("/usr/lib/libIOReport.dylib")?;
    macro_rules! sym {
        ($lib:expr, $name:literal) => {
            // SAFETY: each field's type is the symbol's C signature.
            *unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
                .with_context(|| format!("{} has no {}", stringify!($lib), $name))?
        };
    }
    Ok(Lib {
        string_create: sym!(cf, "CFStringCreateWithCString"),
        string_get: sym!(cf, "CFStringGetCString"),
        release: sym!(cf, "CFRelease"),
        dict_get: sym!(cf, "CFDictionaryGetValue"),
        array_count: sym!(cf, "CFArrayGetCount"),
        array_get: sym!(cf, "CFArrayGetValueAtIndex"),
        type_of: sym!(cf, "CFGetTypeID"),
        data_type: sym!(cf, "CFDataGetTypeID"),
        data_len: sym!(cf, "CFDataGetLength"),
        data_ptr: sym!(cf, "CFDataGetBytePtr"),
        number_type: sym!(cf, "CFNumberGetTypeID"),
        number_get: sym!(cf, "CFNumberGetValue"),
        service_matching: sym!(iokit, "IOServiceMatching"),
        service_by_name: sym!(iokit, "IOServiceNameMatching"),
        matching_service: sym!(iokit, "IOServiceGetMatchingService"),
        entry_property: sym!(iokit, "IORegistryEntryCreateCFProperty"),
        object_class: sym!(iokit, "IOObjectGetClass"),
        object_release: sym!(iokit, "IOObjectRelease"),
        copy_channels: sym!(ioreport, "IOReportCopyChannelsInGroup"),
        merge_channels: sym!(ioreport, "IOReportMergeChannels"),
        subscribe: sym!(ioreport, "IOReportCreateSubscription"),
        samples: sym!(ioreport, "IOReportCreateSamples"),
        samples_delta: sym!(ioreport, "IOReportCreateSamplesDelta"),
        channel_group: sym!(ioreport, "IOReportChannelGetGroup"),
        channel_name: sym!(ioreport, "IOReportChannelGetChannelName"),
        unit_label: sym!(ioreport, "IOReportChannelGetUnitLabel"),
        state_count: sym!(ioreport, "IOReportStateGetCount"),
        state_residency: sym!(ioreport, "IOReportStateGetResidency"),
        simple_value: sym!(ioreport, "IOReportSimpleGetIntegerValue"),
        _libs: [cf, iokit, ioreport],
    })
}

/// A CoreFoundation object this code owns (from a Create or Copy call), released on drop.
struct Owned(unsafe extern "C" fn(CfRef), CfRef);

impl Owned {
    fn new(lib: &'static Lib, r: CfRef) -> Option<Owned> {
        (!r.is_null()).then(|| Owned(lib.release, r))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a non-null Create or Copy result, released once here.
        unsafe { (self.0)(self.1) }
    }
}

fn cf_string(lib: &'static Lib, s: &str) -> Result<Owned> {
    let c = CString::new(s)?;
    let r = unsafe { (lib.string_create)(std::ptr::null(), c.as_ptr(), CF_UTF8) };
    Owned::new(lib, r).ok_or_else(|| anyhow!("couldn't make a CFString"))
}

/// A CFString's text; empty for null or text that doesn't fit.
fn rust_string(lib: &Lib, s: CfRef) -> String {
    let mut buf = [0 as c_char; 256];
    let ok = !s.is_null() && unsafe { (lib.string_get)(s, buf.as_mut_ptr(), 256, CF_UTF8) } != 0;
    let text = ok.then(|| unsafe { CStr::from_ptr(buf.as_ptr()) });
    text.map(|t| t.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What IORegistry says about the GPU, read once.
pub(crate) struct GpuInfo {
    /// The AGX accelerator's class, for example "AGXAcceleratorG13X".
    pub(crate) agx_class: Option<String>,
    pub(crate) cores: Option<u32>,
    /// The P-state frequency table, MHz, from pmgr's `voltage-states9`; empty when it
    /// isn't there or isn't a frequency table.
    pub(crate) mhz: Vec<u32>,
}

pub(crate) fn gpu_info() -> Result<GpuInfo> {
    let lib = lib()?;
    let service = |matching: CfMut| unsafe { (lib.matching_service)(0, matching) };
    let agx = service(unsafe { (lib.service_matching)(c"AGXAccelerator".as_ptr()) });
    if agx == 0 {
        return Err(super::NoAppleGpu.into());
    }
    let mut class = [0 as c_char; 128];
    let named = unsafe { (lib.object_class)(agx, class.as_mut_ptr()) } == 0;
    let agx_class = named.then(|| unsafe { CStr::from_ptr(class.as_ptr()) });
    let agx_class = agx_class.map(|c| c.to_string_lossy().into_owned());
    let cores = property(lib, agx, "gpu-core-count").and_then(|p| number(lib, &p));
    unsafe { (lib.object_release)(agx) };
    let pmgr = service(unsafe { (lib.service_by_name)(c"pmgr".as_ptr()) });
    let mhz = (pmgr != 0)
        .then(|| property(lib, pmgr, "voltage-states9"))
        .flatten()
        .and_then(|p| data(lib, &p))
        .and_then(|raw| ioreport::freq_table_mhz(&raw))
        .unwrap_or_default();
    if pmgr != 0 {
        unsafe { (lib.object_release)(pmgr) };
    }
    Ok(GpuInfo {
        agx_class,
        cores,
        mhz,
    })
}

fn property(lib: &'static Lib, entry: u32, key: &str) -> Option<Owned> {
    let key = cf_string(lib, key).ok()?;
    let r = unsafe { (lib.entry_property)(entry, key.1, std::ptr::null(), 0) };
    Owned::new(lib, r)
}

fn data(lib: &Lib, p: &Owned) -> Option<Vec<u8>> {
    if unsafe { (lib.type_of)(p.1) != (lib.data_type)() } {
        return None;
    }
    let (ptr, len) = unsafe { ((lib.data_ptr)(p.1), (lib.data_len)(p.1)) };
    let len = usize::try_from(len).ok()?;
    if ptr.is_null() || len == 0 {
        return Some(Vec::new());
    }
    // SAFETY: non-null, valid for `len` bytes while `p` lives.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
}

fn number(lib: &Lib, p: &Owned) -> Option<u32> {
    let mut v: i64 = 0;
    let ok = unsafe {
        (lib.type_of)(p.1) == (lib.number_type)()
            && (lib.number_get)(p.1, CF_SINT64, (&raw mut v).cast()) != 0
    };
    if ok {
        return u32::try_from(v).ok();
    }
    // gpu-core-count is a CFData holding a u32 on some machines.
    let raw = data(lib, p)?;
    Some(u32::from_le_bytes(raw.get(..4)?.try_into().ok()?))
}

/// An IOReport subscription to GPUPH, the energy channels and the DCS bandwidth bins.
pub(crate) struct Reader {
    lib: &'static Lib,
    sub: Owned,
    subbed: Owned,
    prev: Owned,
    prev_at: Instant,
}

// SAFETY: a Reader owns its CF objects and is moved, never shared.
unsafe impl Send for Reader {}

impl Reader {
    pub(crate) fn open() -> Result<Reader> {
        let lib = lib()?;
        let (stats, pstates, energy) = (
            cf_string(lib, "GPU Stats")?,
            cf_string(lib, "GPU Performance States")?,
            cf_string(lib, "Energy Model")?,
        );
        let (pmp, dcs_bw) = (cf_string(lib, "PMP")?, cf_string(lib, "DCS BW")?);
        let chans = unsafe {
            let chans = (lib.copy_channels)(stats.1, pstates.1, 0, 0, 0);
            let more = (lib.copy_channels)(energy.1, std::ptr::null(), 0, 0, 0);
            let more = Owned::new(lib, more);
            if let (false, Some(m)) = (chans.is_null(), &more) {
                (lib.merge_channels)(chans, m.1 as CfMut, std::ptr::null());
            }
            let dcs = (lib.copy_channels)(pmp.1, dcs_bw.1, 0, 0, 0);
            if let (false, Some(d)) = (chans.is_null(), Owned::new(lib, dcs)) {
                (lib.merge_channels)(chans, d.1 as CfMut, std::ptr::null());
            }
            Owned::new(lib, chans).ok_or_else(|| anyhow!("IOReport has no GPU Stats channels"))?
        };
        let mut subbed: CfMut = std::ptr::null_mut();
        let null = std::ptr::null();
        let sub = unsafe { (lib.subscribe)(null, chans.1 as CfMut, &raw mut subbed, 0, null) };
        let (Some(sub), Some(subbed)) = (Owned::new(lib, sub), Owned::new(lib, subbed)) else {
            bail!("couldn't subscribe to IOReport's GPU channels");
        };
        let prev = take(lib, &sub, &subbed)?;
        let prev_at = Instant::now();
        let mut reader = Reader {
            lib,
            sub,
            subbed,
            prev,
            prev_at,
        };
        std::thread::sleep(std::time::Duration::from_millis(20));
        reader
            .read()
            .context("IOReport's GPU channels didn't read")?;
        Ok(reader)
    }

    /// The interval since the previous read.
    pub(crate) fn read(&mut self) -> Result<Interval> {
        let called = Instant::now();
        let cur = take(self.lib, &self.sub, &self.subbed)?;
        let at = Instant::now();
        let delta = unsafe { (self.lib.samples_delta)(self.prev.1, cur.1, std::ptr::null()) };
        let delta = Owned::new(self.lib, delta).ok_or_else(|| anyhow!("IOReport gave no delta"))?;
        let nanos = |from: Instant| u64::try_from(at.duration_since(from).as_nanos());
        let dt_ns = nanos(self.prev_at).unwrap_or(u64::MAX);
        let taken_after_ns = nanos(called).unwrap_or(u64::MAX);
        self.prev = cur;
        self.prev_at = at;
        ioreport::checked(interval(self.lib, &delta, (dt_ns, taken_after_ns))?)
            .map_err(|e| anyhow!(e))
    }
}

fn take(lib: &'static Lib, sub: &Owned, subbed: &Owned) -> Result<Owned> {
    let s = unsafe { (lib.samples)(sub.1, subbed.1 as CfMut, std::ptr::null()) };
    Owned::new(lib, s).ok_or_else(|| anyhow!("IOReport gave no sample"))
}

/// The GPUPH residencies and GPU energy in a delta, whose channels are the CFArray under
/// "IOReportChannels", as macmon reads them.
fn interval(
    lib: &'static Lib,
    delta: &Owned,
    (dt_ns, taken_after_ns): (u64, u64),
) -> Result<Interval> {
    let mut iv = Interval {
        dt_ns,
        taken_after_ns,
        residency: Vec::new(),
        ..Interval::default()
    };
    let mut energy = Vec::new();
    let key = cf_string(lib, "IOReportChannels")?;
    let channels = unsafe { (lib.dict_get)(delta.1, key.1) };
    if channels.is_null() {
        bail!("IOReport's delta has no channels");
    }
    let n = unsafe { (lib.array_count)(channels) };
    for i in 0..n {
        let (ch, group, name) = unsafe {
            let ch = (lib.array_get)(channels, i);
            let group = rust_string(lib, (lib.channel_group)(ch));
            (ch, group, rust_string(lib, (lib.channel_name)(ch)))
        };
        if group == "GPU Stats" && name == "GPUPH" {
            let residency: Vec<u64> = unsafe {
                (0..(lib.state_count)(ch).max(0))
                    .map(|s| (lib.state_residency)(ch, s).max(0) as u64)
                    .collect()
            };
            ioreport::add_residency(&mut iv.residency, &residency).map_err(|e| anyhow!(e))?;
        } else if group == "PMP" && name == "AMCC RD+WR" {
            // Not the AGX channels beside it: their bins stop at 32 GB/s.
            iv.dcs = unsafe {
                (0..(lib.state_count)(ch).max(0))
                    .map(|s| (lib.state_residency)(ch, s).max(0) as u64)
                    .collect()
            };
        } else if group == "Energy Model" && name.starts_with("GPU") {
            let (value, unit) = unsafe {
                (
                    (lib.simple_value)(ch, 0),
                    rust_string(lib, (lib.unit_label)(ch)),
                )
            };
            energy.push((name, unit, value));
        }
    }
    (iv.gpu_mj, iv.energy_mj) = ioreport::gpu_energy_mj(&energy);
    Ok(iv)
}

/// A `sysctl` string, for example `machdep.cpu.brand_string`.
pub(crate) fn sysctl(name: &CStr) -> Option<String> {
    let mut buf = [0u8; 256];
    let mut len = buf.len();
    let (old, null) = (buf.as_mut_ptr().cast(), std::ptr::null_mut());
    let rc = unsafe { libc::sysctlbyname(name.as_ptr(), old, &raw mut len, null, 0) };
    let text = buf.get(..len).filter(|_| rc == 0)?;
    let text = text.split(|&b| b == 0).next()?;
    Some(String::from_utf8_lossy(text).trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests;
