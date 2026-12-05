//! Loading the gfx942 code object through the HIP runtime. The runtime is behind
//! `Runtime`, so the refusals are tested without a GPU; `Hip` is libamdhip64.

#![deny(unsafe_op_in_unsafe_fn)]

use super::OBJECT;
use anyhow::{anyhow, bail, Context as _, Result};
use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// The lowest HIP major version that loads the object: it is built as code object v6,
/// which ROCm 6.3 introduced; the build recipe records the version it was made with.
pub(in crate::calibrate) const MIN_HIP_MAJOR: i32 = 7;

/// `EM_AMDGPU` and the `EF_AMDGPU_MACH` of gfx942 in an AMDGPU ELF header.
const EM_AMDGPU: u16 = 224;
const MACH_MASK: u32 = 0xff;
const MACH_GFX942: u32 = 0x4c;

/// hip_version.h: `major * 10_000_000 + minor * 100_000 + patch`.
fn hip_major(version: i32) -> i32 {
    version / 10_000_000
}

fn hip_text(version: i32) -> String {
    let (major, rest) = (hip_major(version), version % 10_000_000);
    format!("HIP {major}.{}.{}", rest / 100_000, rest % 100_000)
}

/// The GPU target the object was built for, from its ELF header.
pub(in crate::calibrate) fn object_target(image: &[u8]) -> Result<String> {
    let bad = || anyhow!("the code object is not an AMDGPU ELF file");
    if image.len() < 52 || image[..4] != *b"\x7fELF" {
        return Err(bad());
    }
    let machine = u16::from_le_bytes([image[18], image[19]]);
    let flags = u32::from_le_bytes([image[48], image[49], image[50], image[51]]);
    if machine != EM_AMDGPU {
        return Err(bad());
    }
    Ok(match flags & MACH_MASK {
        MACH_GFX942 => "gfx942".to_string(),
        other => format!("an AMDGPU target (EF_AMDGPU_MACH {other:#x})"),
    })
}

/// The device's target from a properties struct's bytes: the first NUL-ended string
/// that starts `gfx`, which is `gcnArchName` (no other field begins so). The target
/// is what precedes the features, as in `gfx942:sramecc+:xnack-`.
pub(in crate::calibrate) fn device_target(props: &[u8]) -> Option<String> {
    props.split(|b| *b == 0).find_map(|s| {
        let text = std::str::from_utf8(s).ok()?;
        let target = text.split(':').next()?;
        let digits = target.strip_prefix("gfx")?;
        (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_alphanumeric()))
            .then(|| target.to_string())
    })
}

/// `multiProcessorCount` of `hipDeviceProp_tR0600`, the device's CUs, from the struct's
/// bytes: offset 388, as the 10.2 header lays it out.
pub(in crate::calibrate) fn device_cus(props: &[u8]) -> Option<u32> {
    let word = props.get(388..392)?;
    let count = i32::from_le_bytes(word.try_into().ok()?);
    (1..=MAX_CUS).contains(&count).then_some(count as u32)
}

/// More CUs than any AMD GPU has, so a larger count is a misread.
const MAX_CUS: i32 = 1024;

/// The refusal, or `Ok` when the runtime and the device take the object.
pub(in crate::calibrate) fn check(runtime: i32, device: &str, image: &[u8]) -> Result<()> {
    let built = object_target(image)?;
    if hip_major(runtime) < MIN_HIP_MAJOR {
        bail!(
            "the HIP runtime is {}; the code object needs HIP {MIN_HIP_MAJOR} or later \
             (code object target {built}, device {device})",
            hip_text(runtime)
        );
    }
    if built != device {
        bail!(
            "code object target {built}, device {device} ({})",
            hip_text(runtime)
        );
    }
    Ok(())
}

/// What the loader needs of a HIP runtime.
pub(in crate::calibrate) trait Runtime {
    type Module;
    /// `hipRuntimeGetVersion`.
    fn version(&self) -> Result<i32>;
    /// The device's `gcnArchName` target, such as `gfx942`.
    fn target(&self) -> Result<String>;
    /// Makes this device the thread's current one, which a load goes to.
    fn select(&self) -> Result<()>;
    /// `hipModuleLoadData` of the embedded `OBJECT`.
    fn load(&self) -> Result<Self::Module>;
}

/// The embedded object's module, loaded only when the runtime and the device take it.
pub(in crate::calibrate) fn load_object<R: Runtime>(rt: &R) -> Result<R::Module> {
    check(rt.version()?, &rt.target()?, OBJECT)?;
    rt.select()?;
    rt.load().context("hipModuleLoadData")
}

pub(super) type HipResult = c_int;
pub(super) type Handle = *mut c_void;

/// `hipDeviceProp_tR0600` is 1472 bytes with 8-byte alignment (sizeof and alignof
/// compiled against ROCm 10.2's hip_runtime_api.h).
const PROPS_STRUCT_BYTES: usize = 1472;

/// The buffer `hipGetDevicePropertiesR0600` fills: 8-aligned, and larger than the
/// struct so a later runtime's longer one cannot write past it.
#[repr(C, align(8))]
struct Props([u8; 4096]);

const _: () = assert!(std::mem::size_of::<Props>() >= PROPS_STRUCT_BYTES);

/// libamdhip64's functions used here, with their hip_runtime_api.h signatures.
pub(in crate::calibrate) struct Hip {
    _lib: libloading::Library,
    device: c_int,
    set_device: unsafe extern "C" fn(c_int) -> HipResult,
    version: unsafe extern "C" fn(*mut c_int) -> HipResult,
    properties: unsafe extern "C" fn(*mut c_void, c_int) -> HipResult,
    module_load: unsafe extern "C" fn(*mut Handle, *const c_void) -> HipResult,
    module_unload: unsafe extern "C" fn(Handle) -> HipResult,
    error_string: unsafe extern "C" fn(HipResult) -> *const c_char,
}

macro_rules! sym {
    ($lib:expr, $name:literal) => {{
        *unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
            .with_context(|| format!("libamdhip64 lacks {}", $name))?
    }};
}

impl Hip {
    /// The runtime's index of the device.
    pub(super) fn ordinal(&self) -> i32 {
        self.device
    }

    /// The runtime's function `name`, as the signature `T` hip_runtime_api.h gives it.
    pub(super) fn symbol<T: Copy>(&self, name: &str) -> Result<T> {
        let sym = unsafe { self._lib.get::<T>(name.as_bytes()) };
        Ok(*sym.with_context(|| format!("libamdhip64 lacks {name}"))?)
    }

    /// Opens libamdhip64 and the GPU at `bus_id` (`0000:c1:00.0`).
    pub(in crate::calibrate) fn open(bus_id: &str) -> Result<Self> {
        let names = ["libamdhip64.so", "libamdhip64.so.7", "libamdhip64.so.6"];
        let lib = names
            .iter()
            .find_map(|n| unsafe { libloading::Library::new(*n) }.ok())
            .ok_or_else(|| anyhow!("could not load libamdhip64.so"))?;
        let init: unsafe extern "C" fn(u32) -> HipResult = sym!(lib, "hipInit");
        let by_bus: unsafe extern "C" fn(*mut c_int, *const c_char) -> HipResult =
            sym!(lib, "hipDeviceGetByPCIBusId");
        let set_device = sym!(lib, "hipSetDevice");
        let mut hip = Hip {
            device: 0,
            set_device,
            version: sym!(lib, "hipRuntimeGetVersion"),
            properties: sym!(lib, "hipGetDevicePropertiesR0600"),
            module_load: sym!(lib, "hipModuleLoadData"),
            module_unload: sym!(lib, "hipModuleUnload"),
            error_string: sym!(lib, "hipGetErrorString"),
            _lib: lib,
        };
        let id = CString::new(bus_id).context("the PCI bus ID has a NUL")?;
        hip.check(unsafe { init(0) }, "hipInit")?;
        let mut device = 0;
        let rc = unsafe { by_bus(&raw mut device, id.as_ptr()) };
        hip.check(rc, "hipDeviceGetByPCIBusId")?;
        hip.device = device;
        (&hip).select()?;
        Ok(hip)
    }

    fn properties(&self) -> Result<Props> {
        let mut props = Props([0; 4096]);
        let rc = unsafe { (self.properties)((&raw mut props).cast(), self.device) };
        self.check(rc, "hipGetDeviceProperties")?;
        Ok(props)
    }

    /// The device's CU count, from its properties.
    pub(super) fn compute_units(&self) -> Result<u32> {
        let props = self.properties()?;
        device_cus(&props.0).ok_or_else(|| anyhow!("the device properties give no CU count"))
    }

    pub(super) fn check(&self, rc: HipResult, what: &str) -> Result<()> {
        if rc == 0 {
            return Ok(());
        }
        let text = unsafe { CStr::from_ptr((self.error_string)(rc)) };
        bail!("{what}: {} (HIP error {rc})", text.to_string_lossy())
    }
}

/// A loaded module, unloaded on drop.
pub(in crate::calibrate) struct Module<'h> {
    hip: &'h Hip,
    handle: Handle,
}

impl Module<'_> {
    /// The module's handle, which stays loaded until the process ends.
    pub(super) fn into_raw(self) -> Handle {
        let handle = self.handle;
        std::mem::forget(self);
        handle
    }
}

impl Drop for Module<'_> {
    fn drop(&mut self) {
        let _ = unsafe { (self.hip.module_unload)(self.handle) };
    }
}

impl<'h> Runtime for &'h Hip {
    type Module = Module<'h>;

    fn version(&self) -> Result<i32> {
        let mut v = 0;
        self.check(
            unsafe { (self.version)(&raw mut v) },
            "hipRuntimeGetVersion",
        )?;
        Ok(v)
    }

    fn target(&self) -> Result<String> {
        let props = self.properties()?;
        device_target(&props.0).ok_or_else(|| anyhow!("the device properties name no gfx target"))
    }

    fn select(&self) -> Result<()> {
        self.check(unsafe { (self.set_device)(self.device) }, "hipSetDevice")
    }

    fn load(&self) -> Result<Module<'h>> {
        let mut handle: Handle = std::ptr::null_mut();
        let rc = unsafe { (self.module_load)(&raw mut handle, OBJECT.as_ptr().cast()) };
        self.check(rc, "hipModuleLoadData")?;
        Ok(Module { hip: self, handle })
    }
}
