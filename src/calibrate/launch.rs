//! Running kernels through the CUDA driver API.
//!
//! Kernels are PTX text (`kernels.rs`), which the driver compiles when the module loads,
//! so only libcuda is needed. libcuda is opened here, and the GPU is found by its PCI bus
//! ID, so nothing depends on how CUDA numbers devices. Everything runs on the thread that
//! made the context, which stays current on it.

#![deny(unsafe_op_in_unsafe_fn)]

use super::backend::{Backend, DeviceBuffer, DeviceTimer};
use super::kernels;
use super::rig::finish::StampClock;
use crate::collect::load_error_text;
use anyhow::{anyhow, bail, Context as _, Result};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::marker::PhantomData;

type CuResult = c_int;
/// cuda.h's `CUDA_ERROR_NOT_READY`: an event's work is still running.
const CUDA_ERROR_NOT_READY: CuResult = 600;
type Handle = *mut c_void;
type DevicePtr = u64;
type LaunchKernel = unsafe extern "C" fn(
    Handle,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    c_uint,
    Handle,
    *mut *mut c_void,
    *mut *mut c_void,
) -> CuResult;

/// Calls driver function `$f` of `$api` and turns its result into an error naming `$what`.
macro_rules! drv {
    ($api:expr, $f:ident($($a:expr),* $(,)?), $what:expr) => {{
        let api: &Api = $api;
        // SAFETY: args are live locals or handles made here, typed per cuda.h.
        let rc = unsafe { (api.$f)($($a),*) };
        api.check(rc, $what)
    }};
}

/// The symbol `$name` of `$lib`, as the field type it fills.
macro_rules! sym {
    ($lib:expr, $name:literal) => {{
        // SAFETY: the field type is cuda.h's signature; lib is never unloaded.
        *unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
            .with_context(|| format!("libcuda lacks {}", $name))?
    }};
}

/// The driver functions used here, with their cuda.h signatures. The `_v2` names are the
/// ones cuda.h's unsuffixed macros resolve to; R450 drivers and later have all of them.
struct Api {
    _lib: libloading::Library,
    init: unsafe extern "C" fn(c_uint) -> CuResult,
    device_by_bus: unsafe extern "C" fn(*mut c_int, *const c_char) -> CuResult,
    device_attribute: unsafe extern "C" fn(*mut c_int, c_int, c_int) -> CuResult,
    ctx_create: unsafe extern "C" fn(*mut Handle, c_uint, c_int) -> CuResult,
    ctx_destroy: unsafe extern "C" fn(Handle) -> CuResult,
    ctx_synchronize: unsafe extern "C" fn() -> CuResult,
    mem_alloc: unsafe extern "C" fn(*mut DevicePtr, usize) -> CuResult,
    mem_free: unsafe extern "C" fn(DevicePtr) -> CuResult,
    mem_info: unsafe extern "C" fn(*mut usize, *mut usize) -> CuResult,
    memset_d8: unsafe extern "C" fn(DevicePtr, u8, usize) -> CuResult,
    memcpy_dtoh: unsafe extern "C" fn(*mut c_void, DevicePtr, usize) -> CuResult,
    module_load: unsafe extern "C" fn(*mut Handle, *const c_void) -> CuResult,
    module_unload: unsafe extern "C" fn(Handle) -> CuResult,
    module_function: unsafe extern "C" fn(*mut Handle, Handle, *const c_char) -> CuResult,
    func_attribute: unsafe extern "C" fn(Handle, c_int, c_int) -> CuResult,
    launch_kernel: LaunchKernel,
    event_create: unsafe extern "C" fn(*mut Handle, c_uint) -> CuResult,
    event_record: unsafe extern "C" fn(Handle, Handle) -> CuResult,
    event_query: unsafe extern "C" fn(Handle) -> CuResult,
    event_sync: unsafe extern "C" fn(Handle) -> CuResult,
    event_elapsed: unsafe extern "C" fn(*mut f32, Handle, Handle) -> CuResult,
    event_destroy: unsafe extern "C" fn(Handle) -> CuResult,
    error_string: unsafe extern "C" fn(CuResult, *mut *const c_char) -> CuResult,
}

impl Api {
    /// Opens libcuda and initializes the driver, which is idempotent.
    fn load() -> Result<&'static Api> {
        // SAFETY: libcuda's initializers have no preconditions.
        let lib = unsafe { libloading::Library::new("libcuda.so.1") }
            .map_err(|e| anyhow!("could not load libcuda.so.1: {}", load_error_text(&e)))?;
        let api = Api {
            init: sym!(lib, "cuInit"),
            device_by_bus: sym!(lib, "cuDeviceGetByPCIBusId"),
            device_attribute: sym!(lib, "cuDeviceGetAttribute"),
            ctx_create: sym!(lib, "cuCtxCreate_v2"),
            ctx_destroy: sym!(lib, "cuCtxDestroy_v2"),
            ctx_synchronize: sym!(lib, "cuCtxSynchronize"),
            mem_alloc: sym!(lib, "cuMemAlloc_v2"),
            mem_free: sym!(lib, "cuMemFree_v2"),
            mem_info: sym!(lib, "cuMemGetInfo_v2"),
            memset_d8: sym!(lib, "cuMemsetD8_v2"),
            memcpy_dtoh: sym!(lib, "cuMemcpyDtoH_v2"),
            module_load: sym!(lib, "cuModuleLoadData"),
            module_unload: sym!(lib, "cuModuleUnload"),
            module_function: sym!(lib, "cuModuleGetFunction"),
            func_attribute: sym!(lib, "cuFuncSetAttribute"),
            launch_kernel: sym!(lib, "cuLaunchKernel"),
            event_create: sym!(lib, "cuEventCreate"),
            event_record: sym!(lib, "cuEventRecord"),
            event_query: sym!(lib, "cuEventQuery"),
            event_sync: sym!(lib, "cuEventSynchronize"),
            event_elapsed: sym!(lib, "cuEventElapsedTime"),
            event_destroy: sym!(lib, "cuEventDestroy_v2"),
            error_string: sym!(lib, "cuGetErrorString"),
            _lib: lib,
        };
        let api: &'static Api = Box::leak(Box::new(api));
        drv!(api, init(0), "cuInit")?;
        Ok(api)
    }

    fn check(&self, rc: CuResult, what: &str) -> Result<()> {
        if rc == 0 {
            return Ok(());
        }
        let mut msg: *const c_char = std::ptr::null();
        // SAFETY: msg is a live local the call writes one pointer to.
        let got = unsafe { (self.error_string)(rc, &raw mut msg) };
        let text = if got == 0 && !msg.is_null() {
            // SAFETY: on success msg is a static NUL-terminated string.
            unsafe { CStr::from_ptr(msg) }
                .to_string_lossy()
                .into_owned()
        } else {
            "unknown error".into()
        };
        bail!("{what}: {text} (CUDA error {rc})")
    }
}

/// Device attributes read here (`CUdevice_attribute` in cuda.h).
#[derive(Clone, Copy)]
pub(super) enum Attribute {
    MultiprocessorCount = 16,
    L2CacheSize = 38,
    MaxThreadsPerMultiprocessor = 39,
    ComputeCapabilityMajor = 75,
    ComputeCapabilityMinor = 76,
    MaxSharedMemoryPerMultiprocessor = 81,
    MaxSharedMemoryPerBlockOptin = 97,
}

/// `CU_FUNC_ATTRIBUTE_MAX_DYNAMIC_SHARED_SIZE_BYTES` in cuda.h.
const MAX_DYNAMIC_SHARED_SIZE_BYTES: c_int = 8;

/// A CUDA context on one device, current on the thread that made it.
pub(super) struct Context {
    api: &'static Api,
    ctx: Handle,
    device: c_int,
}

impl Context {
    /// A context on the GPU at `bus_id`, NVML's spelling of its PCI bus ID.
    pub(super) fn new(bus_id: &str) -> Result<Self> {
        let api = Api::load()?;
        let id = CString::new(bus_id).context("the PCI bus ID has a NUL")?;
        let mut device = 0;
        drv!(
            api,
            device_by_bus(&raw mut device, id.as_ptr()),
            "cuDeviceGetByPCIBusId"
        )?;
        let mut ctx: Handle = std::ptr::null_mut();
        drv!(api, ctx_create(&raw mut ctx, 0, device), "cuCtxCreate")?;
        Ok(Context { api, ctx, device })
    }

    pub(super) fn attribute(&self, a: Attribute) -> Result<i32> {
        let mut v = 0;
        let call = drv!(
            self.api,
            device_attribute(&raw mut v, a as c_int, self.device),
            "cuDeviceGetAttribute"
        );
        call.map(|()| v)
    }

    /// Waits for all work in the context to finish.
    pub(super) fn synchronize(&self) -> Result<()> {
        drv!(self.api, ctx_synchronize(), "cuCtxSynchronize")
    }

    /// Loads PTX `ptx`, which the driver compiles for this device.
    pub(super) fn load(&self, ptx: &str) -> Result<Module<'_>> {
        let text = CString::new(ptx).context("PTX contains a NUL")?;
        let mut module: Handle = std::ptr::null_mut();
        drv!(
            self.api,
            module_load(&raw mut module, text.as_ptr().cast()),
            "cuModuleLoadData"
        )?;
        Ok(Module { ctx: self, module })
    }

    /// The bytes of device memory not in use.
    pub(super) fn free_memory(&self) -> Result<usize> {
        let (mut free, mut total) = (0, 0);
        drv!(
            self.api,
            mem_info(&raw mut free, &raw mut total),
            "cuMemGetInfo"
        )?;
        Ok(free)
    }

    /// `bytes` of device memory, zeroed.
    pub(super) fn alloc(&self, bytes: usize) -> Result<Buffer<'_>> {
        let mut ptr: DevicePtr = 0;
        drv!(self.api, mem_alloc(&raw mut ptr, bytes), "cuMemAlloc")?;
        let buf = Buffer {
            ctx: self,
            ptr,
            bytes,
        };
        buf.zero()?;
        Ok(buf)
    }

    /// Two events for timing work on the default stream.
    pub(super) fn timer(&self) -> Result<Timer<'_>> {
        let make = || -> Result<Handle> {
            let mut e: Handle = std::ptr::null_mut();
            drv!(self.api, event_create(&raw mut e, 0), "cuEventCreate")?;
            Ok(e)
        };
        // If the second event fails, dropping `timer` destroys the first.
        let mut timer = Timer {
            ctx: self,
            start: make()?,
            end: std::ptr::null_mut(),
        };
        timer.end = make()?;
        Ok(timer)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        let _ = drv!(self.api, ctx_destroy(self.ctx), "cuCtxDestroy");
    }
}

pub(super) struct Module<'c> {
    ctx: &'c Context,
    module: Handle,
}

impl Module<'_> {
    /// The kernel entry `name`.
    pub(super) fn function(&self, name: &str) -> Result<Function<'_>> {
        let cname = CString::new(name)?;
        let mut f: Handle = std::ptr::null_mut();
        let api = self.ctx.api;
        drv!(
            api,
            module_function(&raw mut f, self.module, cname.as_ptr()),
            "cuModuleGetFunction"
        )
        .with_context(|| format!("kernel {name}"))?;
        Ok(Function {
            api,
            f,
            _module: PhantomData,
        })
    }
}

impl Drop for Module<'_> {
    fn drop(&mut self) {
        let _ = self.ctx.synchronize();
        let _ = drv!(self.ctx.api, module_unload(self.module), "cuModuleUnload");
    }
}

pub(super) struct Function<'m> {
    api: &'static Api,
    f: Handle,
    _module: PhantomData<&'m ()>,
}

impl Function<'_> {
    /// Allows up to `bytes` of dynamic shared memory per block, past the 48 KB default.
    pub(super) fn allow_dynamic_shared(&self, bytes: u32) -> Result<()> {
        let bytes = c_int::try_from(bytes).context("shared memory size")?;
        let attr = MAX_DYNAMIC_SHARED_SIZE_BYTES;
        drv!(
            self.api,
            func_attribute(self.f, attr, bytes),
            "cuFuncSetAttribute"
        )
    }

    /// Queues the FP32 loop on `blocks` SMs for `iters` passes, on the default stream.
    /// `out` and `stamps` must hold a slot per block, which is checked here, and they
    /// stay allocated until the work finishes, since a buffer waits for the context
    /// before it is freed.
    pub(super) fn launch_fp32(
        &self,
        blocks: u32,
        shared: u32,
        iters: u32,
        out: &Buffer<'_>,
        stamps: &Buffer<'_>,
    ) -> Result<()> {
        let threads = blocks as usize * kernels::BLOCK as usize;
        if out.bytes < threads * 4 || stamps.bytes < blocks as usize * kernels::STAMP_BYTES {
            bail!("the buffers are too small for {blocks} blocks");
        }
        let (mut out, mut iters, mut stamps) = (out.ptr, iters, stamps.ptr);
        let mut args = [
            (&raw mut out).cast::<c_void>(),
            (&raw mut iters).cast::<c_void>(),
            (&raw mut stamps).cast::<c_void>(),
        ];
        let (stream, extra) = (std::ptr::null_mut(), std::ptr::null_mut());
        let params = args.as_mut_ptr();
        let block = kernels::BLOCK;
        drv!(
            self.api,
            launch_kernel(self.f, blocks, 1, 1, block, 1, 1, shared, stream, params, extra),
            "cuLaunchKernel"
        )
    }
}

impl Function<'_> {
    /// Queues one copy of `vectors` 16-byte vectors from `src` to `dst` on `blocks` SMs,
    /// on the default stream. The buffers must hold `vectors` of them, which is checked
    /// here, and `stamps` a slot per block.
    pub(super) fn launch_dram(
        &self,
        blocks: u32,
        shared: u32,
        vectors: u64,
        src: &Buffer<'_>,
        dst: &Buffer<'_>,
        stamps: &Buffer<'_>,
    ) -> Result<()> {
        let bytes = vectors as usize * 16;
        if src.bytes < bytes
            || dst.bytes < bytes
            || stamps.bytes < blocks as usize * kernels::STAMP_BYTES
        {
            bail!("the buffers are too small for {blocks} blocks");
        }
        let (mut src, mut dst, mut vectors, mut stamps) = (src.ptr, dst.ptr, vectors, stamps.ptr);
        let mut args = [
            (&raw mut src).cast::<c_void>(),
            (&raw mut dst).cast::<c_void>(),
            (&raw mut vectors).cast::<c_void>(),
            (&raw mut stamps).cast::<c_void>(),
        ];
        let (stream, extra) = (std::ptr::null_mut(), std::ptr::null_mut());
        let params = args.as_mut_ptr();
        let block = kernels::BLOCK;
        drv!(
            self.api,
            launch_kernel(self.f, blocks, 1, 1, block, 1, 1, shared, stream, params, extra),
            "cuLaunchKernel"
        )
    }
}

/// Device memory, freed on drop.
pub(super) struct Buffer<'c> {
    ctx: &'c Context,
    ptr: DevicePtr,
    bytes: usize,
}

impl Buffer<'_> {
    /// Zeroes the buffer, in order with the work queued before and after it.
    pub(super) fn zero(&self) -> Result<()> {
        drv!(
            self.ctx.api,
            memset_d8(self.ptr, 0, self.bytes),
            "cuMemsetD8"
        )
    }

    /// Copies the start of the buffer into `out`, waiting for queued work first.
    pub(super) fn read_u64s(&self, out: &mut [u64]) -> Result<()> {
        let bytes = std::mem::size_of_val(out);
        if bytes > self.bytes {
            bail!("reading {bytes} bytes from a {}-byte buffer", self.bytes);
        }
        let to = out.as_mut_ptr().cast();
        drv!(
            self.ctx.api,
            memcpy_dtoh(to, self.ptr, bytes),
            "cuMemcpyDtoH"
        )
    }
}

impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        let _ = self.ctx.synchronize();
        let _ = drv!(self.ctx.api, mem_free(self.ptr), "cuMemFree");
    }
}

/// A pair of events that time work queued between `start` and `end`.
pub(super) struct Timer<'c> {
    ctx: &'c Context,
    start: Handle,
    end: Handle,
}

impl Timer<'_> {
    pub(super) fn start(&self) -> Result<()> {
        let null = std::ptr::null_mut();
        drv!(
            self.ctx.api,
            event_record(self.start, null),
            "cuEventRecord"
        )
    }

    /// Records the end without waiting, so more work can be queued behind it.
    pub(super) fn end(&self) -> Result<()> {
        let null = std::ptr::null_mut();
        drv!(self.ctx.api, event_record(self.end, null), "cuEventRecord")
    }

    /// Whether the GPU has finished the work before the recorded end, without waiting.
    pub(super) fn done(&self) -> Result<bool> {
        let api = self.ctx.api;
        // SAFETY: `end` is a live event this timer made.
        let rc = unsafe { (api.event_query)(self.end) };
        match rc {
            0 => Ok(true),
            CUDA_ERROR_NOT_READY => Ok(false),
            _ => api.check(rc, "cuEventQuery").map(|()| true),
        }
    }

    /// Records the end, waits for it, and returns the GPU time since `start`, in ms.
    pub(super) fn stop(&self) -> Result<f32> {
        self.end()?;
        self.wait()
    }

    /// Waits for the recorded end and returns the GPU time since `start`, in ms. Work
    /// queued after the end keeps running.
    pub(super) fn wait(&self) -> Result<f32> {
        let api = self.ctx.api;
        drv!(api, event_sync(self.end), "cuEventSynchronize")?;
        let mut ms = 0f32;
        drv!(
            api,
            event_elapsed(&raw mut ms, self.start, self.end),
            "cuEventElapsedTime"
        )?;
        Ok(ms)
    }
}

impl Drop for Timer<'_> {
    fn drop(&mut self) {
        for e in [self.start, self.end] {
            if !e.is_null() {
                let _ = drv!(self.ctx.api, event_destroy(e), "cuEventDestroy");
            }
        }
    }
}

impl Backend for Context {
    type Buffer<'b>
        = Buffer<'b>
    where
        Self: 'b;
    type Timer<'b>
        = Timer<'b>
    where
        Self: 'b;
    type Function<'f>
        = Function<'f>
    where
        Self: 'f;
    const STAMPS: StampClock = StampClock::GlobalTimer;

    fn alloc(&self, bytes: usize) -> Result<Buffer<'_>> {
        Context::alloc(self, bytes)
    }

    fn timer(&self) -> Result<Timer<'_>> {
        Context::timer(self)
    }
}

impl DeviceBuffer for Buffer<'_> {
    fn zero(&self) -> Result<()> {
        Buffer::zero(self)
    }

    fn read_u64s(&self, out: &mut [u64]) -> Result<()> {
        Buffer::read_u64s(self, out)
    }
}

impl DeviceTimer for Timer<'_> {
    fn start(&self) -> Result<()> {
        Timer::start(self)
    }

    fn end(&self) -> Result<()> {
        Timer::end(self)
    }

    fn done(&self) -> Result<bool> {
        Timer::done(self)
    }

    fn stop(&self) -> Result<f32> {
        Timer::stop(self)
    }

    fn wait(&self) -> Result<f32> {
        Timer::wait(self)
    }
}
