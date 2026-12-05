//! The HIP runtime as calibrate drives it: a context, device buffers, event timers and
//! the launch of a gfx942 workload's kernel. `Gpu` is the runtime's calls on raw handles,
//! with the failing call and the runtime's own error text in every error; `HipGpu` is
//! libamdhip64 and a test's fake is another.

use super::loader::{self, Handle, Hip, HipResult, Runtime};
use super::{AmdWorkload, Args, OBJECT, THREADS};
use crate::calibrate::backend::{Backend, DeviceBuffer, DeviceTimer};
use crate::calibrate::kernels::STAMP_BYTES;
use crate::calibrate::rig::finish::StampClock;
use anyhow::{bail, Context as _, Result};
use std::ffi::{c_char, c_int, c_void, CString};

/// A launch's geometry: workgroups, threads and dynamic LDS a workgroup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::calibrate) struct Shape {
    pub(in crate::calibrate) blocks: u32,
    pub(in crate::calibrate) threads: u32,
    pub(in crate::calibrate) shared: u32,
}

/// The runtime's calls. Handles and device pointers are `u64`s the runtime gave.
/// `select` makes the runtime's device the thread's current one, and every wrapper
/// below calls it before its own calls, since the current device is per thread.
pub(in crate::calibrate) trait Gpu {
    /// Which device this is, for comparing the owners of two handles.
    fn device(&self) -> i32;
    fn select(&self) -> Result<()>;
    /// The device's compute units, from the runtime's own properties.
    fn compute_units(&self) -> Result<u32>;
    fn alloc(&self, bytes: usize) -> Result<u64>;
    fn free(&self, ptr: u64) -> Result<()>;
    fn zero(&self, ptr: u64, bytes: usize) -> Result<()>;
    fn read(&self, ptr: u64, out: &mut [u64]) -> Result<()>;
    fn sync(&self) -> Result<()>;
    fn load(&self) -> Result<u64>;
    fn unload(&self, module: u64) -> Result<()>;
    fn function(&self, module: u64, name: &str) -> Result<u64>;
    fn launch(&self, func: u64, shape: Shape, args: &Args) -> Result<()>;
    fn event(&self) -> Result<u64>;
    fn record(&self, event: u64) -> Result<()>;
    fn finished(&self, event: u64) -> Result<bool>;
    fn wait(&self, event: u64) -> Result<()>;
    fn elapsed_ms(&self, from: u64, to: u64) -> Result<f32>;
    fn drop_event(&self, event: u64) -> Result<()>;
}

/// The first error of two results, after both ran.
fn first(a: Result<()>, b: Result<()>) -> Result<()> {
    a.and(b)
}

/// Runs `work` for cleanup on `gpu`'s device, or not at all when it cannot be selected:
/// work on whichever device is current would act on another GPU's objects.
fn release<G: Gpu>(gpu: &G, work: impl FnOnce(&G)) {
    if gpu.select().is_ok() {
        work(gpu);
    }
}

/// A runtime in use.
pub(in crate::calibrate) struct Context<'g, G: Gpu> {
    gpu: &'g G,
}

impl<'g, G: Gpu> Context<'g, G> {
    pub(in crate::calibrate) fn new(gpu: &'g G) -> Self {
        Context { gpu }
    }

    /// The device's compute units.
    pub(in crate::calibrate) fn compute_units(&self) -> Result<u32> {
        self.gpu.select()?;
        self.gpu.compute_units()
    }

    /// `bytes` of device memory, zeroed.
    pub(in crate::calibrate) fn alloc(&self, bytes: usize) -> Result<Buffer<'g, G>> {
        self.gpu.select()?;
        let ptr = self.gpu.alloc(bytes)?;
        let buf = Buffer {
            gpu: self.gpu,
            ptr,
            bytes,
            open: true,
        };
        buf.zero()?;
        Ok(buf)
    }

    /// The code object, loaded: the runtime and the device must take it.
    pub(in crate::calibrate) fn load(&self) -> Result<Module<'g, G>> {
        self.gpu.select()?;
        let module = self.gpu.load()?;
        Ok(Module {
            gpu: self.gpu,
            module,
            open: true,
        })
    }

    /// Two events for timing work queued between `start` and `end`.
    pub(in crate::calibrate) fn timer(&self) -> Result<Timer<'g, G>> {
        self.gpu.select()?;
        let start = self.gpu.event()?;
        let mut timer = Timer {
            gpu: self.gpu,
            start,
            end: 0,
        };
        timer.end = self.gpu.event()?;
        Ok(timer)
    }
}

/// Device memory, freed on drop. `close` frees it and reports what drop would not.
pub(in crate::calibrate) struct Buffer<'g, G: Gpu> {
    gpu: &'g G,
    ptr: u64,
    bytes: usize,
    open: bool,
}

impl<G: Gpu> Buffer<'_, G> {
    /// Zeroes the buffer, in order with the work queued before and after it.
    pub(in crate::calibrate) fn zero(&self) -> Result<()> {
        self.gpu.select()?;
        self.gpu.zero(self.ptr, self.bytes)
    }

    /// Copies the start of the buffer into `out`, waiting for queued work first.
    pub(in crate::calibrate) fn read_u64s(&self, out: &mut [u64]) -> Result<()> {
        let bytes = std::mem::size_of_val(out);
        if bytes > self.bytes {
            bail!("reading {bytes} bytes from a {}-byte buffer", self.bytes);
        }
        self.gpu.select()?;
        self.gpu.read(self.ptr, out)
    }

    /// Waits for the work using the buffer and frees it.
    pub(in crate::calibrate) fn close(mut self) -> Result<()> {
        self.gpu.select()?;
        self.open = false;
        first(self.gpu.sync(), self.gpu.free(self.ptr))
    }
}

impl<G: Gpu> Drop for Buffer<'_, G> {
    fn drop(&mut self) {
        if self.open {
            release(self.gpu, |g| {
                let _ = first(g.sync(), g.free(self.ptr));
            });
        }
    }
}

/// The loaded code object, unloaded on drop. `close` unloads it and reports what drop
/// would not.
pub(in crate::calibrate) struct Module<'g, G: Gpu> {
    gpu: &'g G,
    module: u64,
    open: bool,
}

impl<'g, G: Gpu> Module<'g, G> {
    /// The kernel `w` names, which lives as long as this borrow of the module.
    pub(in crate::calibrate) fn function(
        &self,
        w: &'static AmdWorkload,
    ) -> Result<Function<'_, 'g, G>> {
        self.gpu.select()?;
        let func = self.gpu.function(self.module, w.entry)?;
        Ok(Function {
            module: self,
            func,
            w,
        })
    }

    /// Waits for the work using the module and unloads it.
    pub(in crate::calibrate) fn close(mut self) -> Result<()> {
        self.gpu.select()?;
        self.open = false;
        first(self.gpu.sync(), self.gpu.unload(self.module))
    }
}

impl<G: Gpu> Drop for Module<'_, G> {
    fn drop(&mut self) {
        if self.open {
            release(self.gpu, |g| {
                let _ = first(g.sync(), g.unload(self.module));
            });
        }
    }
}

/// The buffers a launch is given.
pub(in crate::calibrate) struct Bufs<'b, 'g, G: Gpu> {
    pub(in crate::calibrate) out: &'b Buffer<'g, G>,
    pub(in crate::calibrate) src: &'b Buffer<'g, G>,
    pub(in crate::calibrate) dst: &'b Buffer<'g, G>,
    pub(in crate::calibrate) stamps: &'b Buffer<'g, G>,
}

/// One workload's kernel, borrowing the module it is in.
pub(in crate::calibrate) struct Function<'m, 'g, G: Gpu> {
    module: &'m Module<'g, G>,
    func: u64,
    w: &'static AmdWorkload,
}

impl<G: Gpu> Function<'_, '_, G> {
    /// Queues `passes` of the workload on `blocks` workgroups, on the default stream,
    /// with `vecs` 16-byte vectors in each stream buffer. The buffers must be big enough
    /// for what the kernel touches, which is checked here, and stay allocated until the
    /// work finishes. A count the kernel's arguments cannot hold is refused.
    pub(in crate::calibrate) fn launch(
        &self,
        blocks: u32,
        vecs: u64,
        passes: u64,
        b: &Bufs<'_, '_, G>,
    ) -> Result<()> {
        let w = self.w;
        let home = self.module.gpu.device();
        for (buf, name) in [
            (b.out, "out"),
            (b.src, "src"),
            (b.dst, "dst"),
            (b.stamps, "stamps"),
        ] {
            if buf.gpu.device() != home {
                bail!(
                    "{}: the {name} buffer is on another device than the module",
                    w.unit
                );
            }
        }
        let args = Args::new(
            [b.out.ptr, b.src.ptr, b.dst.ptr],
            vecs,
            passes,
            b.stamps.ptr,
        )?;
        let stream = u64::from(args.vecs) * 16;
        let need = [
            (b.stamps.bytes, blocks as usize * STAMP_BYTES, "stamps"),
            (b.out.bytes, THREADS as usize * 4, "out"),
            (b.src.bytes, w.src_bytes(blocks, stream), "src"),
            (b.dst.bytes, w.dst_bytes(stream), "dst"),
        ];
        for (have, want, name) in need {
            if have < want {
                bail!(
                    "{}: the {name} buffer holds {have} bytes; {want} needed",
                    w.unit
                );
            }
        }
        let shape = Shape {
            blocks,
            threads: THREADS,
            shared: w.shared,
        };
        let gpu = self.module.gpu;
        gpu.select()?;
        gpu.launch(self.func, shape, &args)
    }
}

/// A pair of events that time work queued between `start` and `end`. `close` destroys
/// them and reports what drop would not.
pub(in crate::calibrate) struct Timer<'g, G: Gpu> {
    gpu: &'g G,
    start: u64,
    end: u64,
}

impl<G: Gpu> Timer<'_, G> {
    pub(in crate::calibrate) fn start(&self) -> Result<()> {
        self.gpu.select()?;
        self.gpu.record(self.start)
    }

    /// Records the end without waiting, so more work can be queued behind it.
    pub(in crate::calibrate) fn end(&self) -> Result<()> {
        self.gpu.select()?;
        self.gpu.record(self.end)
    }

    /// Whether the GPU has finished the work before the recorded end, without waiting.
    pub(in crate::calibrate) fn done(&self) -> Result<bool> {
        self.gpu.select()?;
        self.gpu.finished(self.end)
    }

    /// Records the end, waits for it, and returns the GPU time since `start`, in ms.
    pub(in crate::calibrate) fn stop(&self) -> Result<f32> {
        self.end()?;
        self.wait()
    }

    /// Waits for the recorded end and returns the GPU time since `start`, in ms.
    pub(in crate::calibrate) fn wait(&self) -> Result<f32> {
        self.gpu.select()?;
        self.gpu.wait(self.end)?;
        self.gpu.elapsed_ms(self.start, self.end)
    }
}

impl<G: Gpu> Drop for Timer<'_, G> {
    fn drop(&mut self) {
        release(self.gpu, |g| {
            for e in [self.start, self.end] {
                if e != 0 {
                    let _ = g.drop_event(e);
                }
            }
        });
    }
}

/// hip_runtime_api.h's `hipErrorNotReady`: an event's work is still running.
const NOT_READY: HipResult = 600;
/// `hipMemcpyDeviceToHost`.
const TO_HOST: c_int = 2;

type Status = HipResult;
type LaunchFn = unsafe extern "C" fn(
    Handle,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    Handle,
    *mut *mut c_void,
    *mut *mut c_void,
) -> Status;

impl<'g, G: Gpu + 'g> Backend for Context<'g, G> {
    type Buffer<'b>
        = Buffer<'g, G>
    where
        Self: 'b;
    type Timer<'b>
        = Timer<'g, G>
    where
        Self: 'b;
    type Function<'f>
        = Function<'f, 'g, G>
    where
        Self: 'f;
    const STAMPS: StampClock = StampClock::Realtime;

    fn alloc(&self, bytes: usize) -> Result<Buffer<'g, G>> {
        Context::alloc(self, bytes)
    }

    fn timer(&self) -> Result<Timer<'g, G>> {
        Context::timer(self)
    }
}

impl<G: Gpu> DeviceBuffer for Buffer<'_, G> {
    fn zero(&self) -> Result<()> {
        Buffer::zero(self)
    }

    fn read_u64s(&self, out: &mut [u64]) -> Result<()> {
        Buffer::read_u64s(self, out)
    }
}

impl<G: Gpu> DeviceTimer for Timer<'_, G> {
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

/// libamdhip64's functions used here, with their hip_runtime_api.h signatures.
pub(in crate::calibrate) struct HipGpu {
    hip: Hip,
    malloc: unsafe extern "C" fn(*mut *mut c_void, usize) -> Status,
    free: unsafe extern "C" fn(*mut c_void) -> Status,
    memset: unsafe extern "C" fn(*mut c_void, c_int, usize) -> Status,
    memcpy: unsafe extern "C" fn(*mut c_void, *const c_void, usize, c_int) -> Status,
    sync: unsafe extern "C" fn() -> Status,
    unload: unsafe extern "C" fn(Handle) -> Status,
    function: unsafe extern "C" fn(*mut Handle, Handle, *const c_char) -> Status,
    launch: LaunchFn,
    event_create: unsafe extern "C" fn(*mut Handle) -> Status,
    event_record: unsafe extern "C" fn(Handle, Handle) -> Status,
    event_query: unsafe extern "C" fn(Handle) -> Status,
    event_sync: unsafe extern "C" fn(Handle) -> Status,
    event_elapsed: unsafe extern "C" fn(*mut f32, Handle, Handle) -> Status,
    event_destroy: unsafe extern "C" fn(Handle) -> Status,
}

impl HipGpu {
    /// The GPU at `bus_id` (`0000:c1:00.0`). The device's target and the runtime's
    /// version are checked against the embedded object before anything is allocated:
    /// the runtime loads its own kernels for a device on its first allocation and
    /// zeroing, and aborts the process on a target it cannot place.
    pub(in crate::calibrate) fn open(bus_id: &str) -> Result<Self> {
        let hip = Hip::open(bus_id)?;
        let rt = &hip;
        loader::check(rt.version()?, &rt.target()?, OBJECT)?;
        Ok(HipGpu {
            malloc: hip.symbol("hipMalloc")?,
            free: hip.symbol("hipFree")?,
            memset: hip.symbol("hipMemset")?,
            memcpy: hip.symbol("hipMemcpy")?,
            sync: hip.symbol("hipDeviceSynchronize")?,
            unload: hip.symbol("hipModuleUnload")?,
            function: hip.symbol("hipModuleGetFunction")?,
            launch: hip.symbol("hipModuleLaunchKernel")?,
            event_create: hip.symbol("hipEventCreate")?,
            event_record: hip.symbol("hipEventRecord")?,
            event_query: hip.symbol("hipEventQuery")?,
            event_sync: hip.symbol("hipEventSynchronize")?,
            event_elapsed: hip.symbol("hipEventElapsedTime")?,
            event_destroy: hip.symbol("hipEventDestroy")?,
            hip,
        })
    }
}

/// Calls runtime function `$f` of `$g` and turns its status into an error naming `$what`.
macro_rules! call {
    ($g:expr, $f:ident($($a:expr),* $(,)?), $what:expr) => {{
        let g: &HipGpu = $g;
        let rc = unsafe { (g.$f)($($a),*) };
        g.hip.check(rc, $what)
    }};
}

impl Gpu for HipGpu {
    fn device(&self) -> i32 {
        self.hip.ordinal()
    }

    fn select(&self) -> Result<()> {
        (&&self.hip).select()
    }

    fn compute_units(&self) -> Result<u32> {
        self.hip.compute_units()
    }

    fn alloc(&self, bytes: usize) -> Result<u64> {
        let mut p: *mut c_void = std::ptr::null_mut();
        call!(self, malloc(&raw mut p, bytes), "hipMalloc")?;
        Ok(p as u64)
    }

    fn free(&self, ptr: u64) -> Result<()> {
        call!(self, free(ptr as *mut c_void), "hipFree")
    }

    fn zero(&self, ptr: u64, bytes: usize) -> Result<()> {
        call!(self, memset(ptr as *mut c_void, 0, bytes), "hipMemset")
    }

    fn read(&self, ptr: u64, out: &mut [u64]) -> Result<()> {
        let bytes = std::mem::size_of_val(out);
        let to = out.as_mut_ptr().cast();
        call!(
            self,
            memcpy(to, ptr as *const c_void, bytes, TO_HOST),
            "hipMemcpy"
        )
    }

    fn sync(&self) -> Result<()> {
        call!(self, sync(), "hipDeviceSynchronize")
    }

    fn load(&self) -> Result<u64> {
        Ok(loader::load_object(&&self.hip)?.into_raw() as u64)
    }

    fn unload(&self, module: u64) -> Result<()> {
        call!(self, unload(module as Handle), "hipModuleUnload")
    }

    fn function(&self, module: u64, name: &str) -> Result<u64> {
        let cname = CString::new(name)?;
        let mut f: Handle = std::ptr::null_mut();
        let rc = unsafe { (self.function)(&raw mut f, module as Handle, cname.as_ptr()) };
        self.hip
            .check(rc, "hipModuleGetFunction")
            .with_context(|| format!("kernel {name}"))?;
        Ok(f as u64)
    }

    fn launch(&self, func: u64, shape: Shape, args: &Args) -> Result<()> {
        let mut a = *args;
        let mut list = [
            (&raw mut a.out).cast::<c_void>(),
            (&raw mut a.src).cast::<c_void>(),
            (&raw mut a.dst).cast::<c_void>(),
            (&raw mut a.vecs).cast::<c_void>(),
            (&raw mut a.iters).cast::<c_void>(),
            (&raw mut a.stamps).cast::<c_void>(),
        ];
        let (stream, extra) = (std::ptr::null_mut(), std::ptr::null_mut());
        let params = list.as_mut_ptr();
        let (blocks, threads, shared) = (shape.blocks, shape.threads, shape.shared);
        call!(
            self,
            launch(
                func as Handle,
                blocks,
                1,
                1,
                threads,
                1,
                1,
                shared,
                stream,
                params,
                extra
            ),
            "hipModuleLaunchKernel"
        )
    }

    fn event(&self) -> Result<u64> {
        let mut e: Handle = std::ptr::null_mut();
        call!(self, event_create(&raw mut e), "hipEventCreate")?;
        Ok(e as u64)
    }

    fn record(&self, event: u64) -> Result<()> {
        let null = std::ptr::null_mut();
        call!(self, event_record(event as Handle, null), "hipEventRecord")
    }

    fn finished(&self, event: u64) -> Result<bool> {
        let rc = unsafe { (self.event_query)(event as Handle) };
        match rc {
            0 => Ok(true),
            NOT_READY => Ok(false),
            _ => self.hip.check(rc, "hipEventQuery").map(|()| true),
        }
    }

    fn wait(&self, event: u64) -> Result<()> {
        call!(self, event_sync(event as Handle), "hipEventSynchronize")
    }

    fn elapsed_ms(&self, from: u64, to: u64) -> Result<f32> {
        let mut ms = 0f32;
        let (a, b) = (from as Handle, to as Handle);
        call!(
            self,
            event_elapsed(&raw mut ms, a, b),
            "hipEventElapsedTime"
        )?;
        Ok(ms)
    }

    fn drop_event(&self, event: u64) -> Result<()> {
        call!(self, event_destroy(event as Handle), "hipEventDestroy")
    }
}

#[cfg(test)]
pub(in crate::calibrate) mod tests;
