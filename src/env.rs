//! The environment variables the binary reads at run time, one constant each.

/// The path to libcupti, tried before the standard locations.
pub(crate) const CUPTI: &str = "DIESCOPE_CUPTI";

/// The PM sampling hardware buffer in MB, for any run.
pub(crate) const CUPTI_HW_BUFFER_MB: &str = "DIESCOPE_CUPTI_HW_BUFFER_MB";

// Test hooks: for the test suite. Integration tests run the built binary, so these
// can't sit behind `cfg(test)`.

/// Set to `1` to let the fake sampler run, so it can't stand in for counters by accident.
/// Set to `fake-device`, it makes `run` open a fake device in place of a GPU, and lets the
/// fake sampler run behind it.
pub(crate) const TEST: &str = "DIESCOPE_TEST";
/// With `DIESCOPE_TEST=fake-device`, the fake device's chip family: `Turing`, or unset for
/// Ampere.
pub(crate) const FAKE_ARCH: &str = "DIESCOPE_FAKE_ARCH";
/// Extra arguments for the sampler child, which is how tests put the fake source's
/// options behind `run`.
pub(crate) const SAMPLER_ARGS: &str = "DIESCOPE_SAMPLER_ARGS";
/// The recording `calibrate` judges on the fake device, by name: a file in
/// `src/calibrate/testdata/`. `ga10x_a10_full_l1` when unset.
pub(crate) const CALIBRATE_RECORDING: &str = "DIESCOPE_CALIBRATE_RECORDING";
/// A folder holding `samples.csv` and `gpu_util.csv` of an MI300X `diescope run`, read
/// by the AMD tests that check those numbers. They skip when it is unset.
#[cfg(test)]
pub(crate) const AMD_RUN_DIR: &str = "DIESCOPE_AMD_RUN_DIR";
/// Folder of a Mac capture's run folders; the Apple tests that read it skip if unset.
#[cfg(test)]
pub(crate) const APPLE_RUN_DIR: &str = "DIESCOPE_APPLE_RUN_DIR";
