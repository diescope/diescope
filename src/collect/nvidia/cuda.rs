//! libcuda, and which CUDA device each NVML device is.
//!
//! NVML numbers GPUs the way nvidia-smi does. CUDA numbers them its own way, and
//! `CUDA_VISIBLE_DEVICES` reorders and hides them. CUPTI takes the CUDA number, so each
//! GPU is matched to its CUDA device by PCI bus ID.

use super::super::{load_error, load_error_text};
use anyhow::{anyhow, bail, Context, Result};
use std::ffi::{c_char, c_int, CStr};
use std::sync::Mutex;

/// libcuda, initialized, with the PCI bus ID of each CUDA device in CUDA's order.
pub(crate) struct Cuda {
    _lib: libloading::Library,
    bus_ids: Vec<String>,
}

/// CUDA's driver can be initialized only once per process, and stays up for its life.
static CUDA: Mutex<Option<&'static Cuda>> = Mutex::new(None);

/// cuInit's result when CUDA sees no device, as with `CUDA_VISIBLE_DEVICES=""`.
const CUDA_ERROR_NO_DEVICE: c_int = 100;

/// libcuda for the life of the process. Loaded and initialized on first use; a failure is
/// retried on the next call.
pub(crate) fn cuda() -> Result<&'static Cuda> {
    let mut slot = CUDA
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(c) = *slot {
        return Ok(c);
    }
    let c: &'static Cuda = Box::leak(Box::new(Cuda::load()?));
    *slot = Some(c);
    Ok(c)
}

impl Cuda {
    fn load() -> Result<Self> {
        type CuInit = unsafe extern "C" fn(u32) -> c_int;
        type CuDeviceGetCount = unsafe extern "C" fn(*mut c_int) -> c_int;
        type CuDeviceGet = unsafe extern "C" fn(*mut c_int, c_int) -> c_int;
        type CuDeviceGetPciBusId = unsafe extern "C" fn(*mut c_char, c_int, c_int) -> c_int;

        // SAFETY: loading libcuda runs its initializers, which have no preconditions.
        let lib = unsafe { libloading::Library::new("libcuda.so.1") }
            .map_err(|e| anyhow!("could not load libcuda.so.1: {}", load_error_text(&e)))?;
        // SAFETY (each symbol below): the type is the CUDA driver API's signature for that
        // name, with CUdevice as an int, and `lib` outlives the symbol, which is used only
        // within this function.
        let init: libloading::Symbol<CuInit> = unsafe { lib.get(b"cuInit") }.map_err(load_error)?;
        // SAFETY: cuInit takes flags, which must be 0, and no pointers.
        match unsafe { init(0) } {
            0 => {}
            CUDA_ERROR_NO_DEVICE => {
                return Ok(Cuda {
                    _lib: lib,
                    bus_ids: Vec::new(),
                })
            }
            rc => bail!("cuInit failed with CUDA error {rc}"),
        }
        // SAFETY: see the symbols comment above.
        let get_count: libloading::Symbol<CuDeviceGetCount> =
            unsafe { lib.get(b"cuDeviceGetCount") }.map_err(load_error)?;
        // SAFETY: as above.
        let get: libloading::Symbol<CuDeviceGet> =
            unsafe { lib.get(b"cuDeviceGet") }.map_err(load_error)?;
        // SAFETY: as above.
        let get_bus_id: libloading::Symbol<CuDeviceGetPciBusId> =
            unsafe { lib.get(b"cuDeviceGetPCIBusId") }.map_err(load_error)?;
        let mut count = 0;
        // SAFETY: `count` is a live local the call writes one int to.
        check(unsafe { get_count(&raw mut count) }, "cuDeviceGetCount")?;
        let mut bus_ids = Vec::new();
        for ordinal in 0..count {
            let mut dev = 0;
            // SAFETY: `dev` is a live local the call writes one int to; `ordinal` is
            // below the count CUDA gave.
            check(unsafe { get(&raw mut dev, ordinal) }, "cuDeviceGet")?;
            // CUDA's documented maximum is 13 characters plus the terminator.
            let mut buf = [0 as c_char; 32];
            // SAFETY: CUDA writes at most `len` bytes, the buffer's size, into `buf`.
            let rc = unsafe { get_bus_id(buf.as_mut_ptr(), buf.len() as c_int, dev) };
            check(rc, "cuDeviceGetPCIBusId")?;
            // Read without trusting CUDA to have written the terminator.
            // c_char is i8 on x86-64 and u8 on aarch64; its byte is the same either way.
            let bytes = buf.map(|c| c.to_ne_bytes()[0]);
            let id = CStr::from_bytes_until_nul(&bytes)
                .context("cuDeviceGetPCIBusId returned an unterminated bus ID")?;
            bus_ids.push(id.to_string_lossy().into_owned());
        }
        Ok(Cuda { _lib: lib, bus_ids })
    }

    /// The CUDA device index of the GPU at `bus_id`, which is NVML's spelling of its PCI
    /// bus ID. The error is the reason, for the GPU's records.
    pub(crate) fn index_of(&self, bus_id: &str) -> Result<usize> {
        let visible = std::env::var("CUDA_VISIBLE_DEVICES").ok();
        match_bus_id(bus_id, &self.bus_ids, visible.as_deref())
    }
}

fn check(rc: c_int, what: &str) -> Result<()> {
    if rc != 0 {
        bail!("{what} failed with CUDA error {rc}");
    }
    Ok(())
}

/// A PCI bus ID as (domain, bus, device, function). NVML pads the domain to 8 hex digits
/// and CUDA to 4, so the two spellings only compare equal once parsed.
fn parse_bus_id(s: &str) -> Option<(u32, u8, u8, u8)> {
    let mut parts = s.trim().split(':');
    let (domain, bus, rest) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (device, function) = rest.split_once('.')?;
    Some((
        u32::from_str_radix(domain, 16).ok()?,
        u8::from_str_radix(bus, 16).ok()?,
        u8::from_str_radix(device, 16).ok()?,
        u8::from_str_radix(function, 16).ok()?,
    ))
}

/// The index in `cuda_bus_ids` of the device at `bus_id`. `visible` is
/// `CUDA_VISIBLE_DEVICES`, named in the reason when it may be what hides the GPU.
fn match_bus_id(bus_id: &str, cuda_bus_ids: &[String], visible: Option<&str>) -> Result<usize> {
    let Some(want) = parse_bus_id(bus_id) else {
        bail!("no CUDA device matched: NVML gave no usable PCI bus ID ({bus_id:?})");
    };
    if let Some(i) = cuda_bus_ids
        .iter()
        .position(|c| parse_bus_id(c) == Some(want))
    {
        return Ok(i);
    }
    match visible {
        Some(v) => bail!(
            "no CUDA device matches PCI bus ID {bus_id}; CUDA_VISIBLE_DEVICES={v:?} may hide it"
        ),
        None => bail!("no CUDA device matches PCI bus ID {bus_id}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(std::string::ToString::to_string).collect()
    }

    // NVML's spelling, with the domain padded to 8 hex digits.
    const A: &str = "00000000:01:00.0";
    const B: &str = "00000000:41:00.0";
    const C: &str = "00000000:C1:00.0";

    #[test]
    fn reversed_order() {
        let cuda = ids(&["0000:C1:00.0", "0000:41:00.0", "0000:01:00.0"]);
        assert_eq!(match_bus_id(A, &cuda, None).unwrap(), 2);
        assert_eq!(match_bus_id(B, &cuda, None).unwrap(), 1);
        assert_eq!(match_bus_id(C, &cuda, None).unwrap(), 0);
    }

    #[test]
    fn a_hidden_device_has_no_match_and_says_why() {
        // CUDA_VISIBLE_DEVICES=2,0 on a three-GPU machine.
        let cuda = ids(&["0000:C1:00.0", "0000:01:00.0"]);
        assert_eq!(match_bus_id(A, &cuda, Some("2,0")).unwrap(), 1);
        let e = match_bus_id(B, &cuda, Some("2,0")).unwrap_err().to_string();
        assert_eq!(
            e,
            "no CUDA device matches PCI bus ID 00000000:41:00.0; \
             CUDA_VISIBLE_DEVICES=\"2,0\" may hide it"
        );
    }

    #[test]
    fn no_cuda_devices_at_all() {
        // CUDA_VISIBLE_DEVICES="" leaves CUDA with nothing.
        let e = match_bus_id(A, &[], Some("")).unwrap_err().to_string();
        assert!(e.contains("CUDA_VISIBLE_DEVICES=\"\""), "{e}");
        let e = match_bus_id(A, &[], None).unwrap_err().to_string();
        assert_eq!(e, "no CUDA device matches PCI bus ID 00000000:01:00.0");
    }

    #[test]
    fn domain_padding_and_case_differ_between_nvml_and_cuda() {
        let cuda = ids(&["0000:c1:00.0"]);
        assert_eq!(match_bus_id(C, &cuda, None).unwrap(), 0);
        // A nonzero domain still has to match.
        let cuda = ids(&["0001:01:00.0", "0000:01:00.0"]);
        assert_eq!(match_bus_id(A, &cuda, None).unwrap(), 1);
        assert_eq!(match_bus_id("00000001:01:00.0", &cuda, None).unwrap(), 0);
        // The function number counts too.
        assert!(match_bus_id("00000000:01:00.1", &cuda, None).is_err());
    }
}
