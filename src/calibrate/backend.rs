//! What the rig needs of a GPU: device memory, event timers, the kernels' function
//! type, and the heat. A backend names these; the rig measures through them and knows
//! no driver.

use super::rig::finish::StampClock;
use anyhow::Result;

/// Device memory the rig zeroes and reads back.
pub(super) trait DeviceBuffer {
    /// Zeroes the buffer, in order with the work queued before and after it.
    fn zero(&self) -> Result<()>;
    /// Copies the start of the buffer into `out`, waiting for queued work first.
    fn read_u64s(&self, out: &mut [u64]) -> Result<()>;
}

/// A pair of events that time work queued between `start` and `end`.
pub(super) trait DeviceTimer {
    fn start(&self) -> Result<()>;
    /// Records the end without waiting, so more work can be queued behind it.
    fn end(&self) -> Result<()>;
    /// Whether the GPU has finished the work before the recorded end, without waiting.
    fn done(&self) -> Result<bool>;
    /// Records the end, waits for it, and returns the GPU time since `start`, in ms.
    fn stop(&self) -> Result<f32>;
    /// Waits for the recorded end and returns the GPU time since `start`, in ms.
    fn wait(&self) -> Result<f32>;
}

/// A GPU the rig can queue work on.
pub(super) trait Backend {
    type Buffer<'b>: DeviceBuffer
    where
        Self: 'b;
    type Timer<'b>: DeviceTimer
    where
        Self: 'b;
    /// A kernel of a loaded module.
    type Function<'f>
    where
        Self: 'f;
    /// The clock the kernels' stamps count in.
    const STAMPS: StampClock;
    fn alloc(&self, bytes: usize) -> Result<Self::Buffer<'_>>;
    fn timer(&self) -> Result<Self::Timer<'_>>;
}

/// The heat of the GPU a load runs on.
pub(super) trait Thermal {
    fn temperature(&self) -> Option<u32>;
    /// The memory clock now, in MHz.
    fn memory_clock(&self) -> Option<u32>;
    /// Why a load must stop now, if it must.
    fn stop_reason(&self) -> Option<String>;
    /// Waits until the GPU may start a load: the reason when it still may not. A
    /// reading that fails is an error, never leave to start.
    fn wait_cool(&self) -> Result<Option<String>>;
    /// What the heat source noted about the load since the last `wait_cool`.
    fn take_notes(&self) -> Vec<String> {
        Vec::new()
    }
}
