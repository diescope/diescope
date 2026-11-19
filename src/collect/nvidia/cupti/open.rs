use super::*;

impl PmSampler<Real> {
    /// Samples `metrics` every `interval_ns` into a counter data image of `max_samples`
    /// (`image_samples`). Those of `optional` the device can't count are left out
    /// (`left_out`), and samples hold the rest in order.
    pub(crate) fn new(
        device: usize,
        metrics: &[&str],
        optional: &[&str],
        interval_ns: u64,
        max_samples: u32,
    ) -> Result<Self> {
        if let Some(why) = broken_reason(device) {
            bail!("{why}");
        }
        let retained = Retained {
            metric_names: metrics
                .iter()
                .map(|m| CString::new(*m))
                .collect::<Result<_, _>>()?,
            metric_ptrs: Vec::new(),
            counter_data: Vec::new(),
            chip_c: CString::default(),
            availability: Vec::new(),
            config: Vec::new(),
            #[cfg(test)]
            canary: Default::default(),
        };
        let real = Real::new(profiler()?, max_samples)?;
        let mut s = PmSampler::with_ops(real, device, interval_ns, retained);
        s.setup(optional)?;
        s.enable()?;
        Ok(s)
    }

    /// Chip name, counter availability, the `optional` metrics left out, host object, and
    /// config image. A failure leaves the host object, if made, for `Drop`.
    fn setup(&mut self, optional: &[&str]) -> Result<()> {
        let c = self.ops.cupti;
        self.chip = chip_name_with(c, self.device)?;
        self.choose_trigger();
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        r.chip_c = CString::new(self.chip.clone())?;

        // Counter availability: first call gets the size, second fills the image.
        let mut p = params!(
            CUpti_PmSampling_GetCounterAvailability_Params,
            pCounterAvailabilityImage
        );
        p.deviceIndex = self.device;
        let what = "cuptiPmSamplingGetCounterAvailability";
        // SAFETY: no pointers set, so CUPTI only writes the size.
        unsafe { call(c, c.cuptiPmSamplingGetCounterAvailability, &mut p, what)? };
        r.availability = vec![0u8; p.counterAvailabilityImageSize];
        p.pCounterAvailabilityImage = r.availability.as_mut_ptr();
        // SAFETY: the image buffer is the size CUPTI just asked for. Retained.
        unsafe { call(c, c.cuptiPmSamplingGetCounterAvailability, &mut p, what)? };

        self.leave_out_unavailable(optional)?;
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        r.metric_ptrs = r.metric_names.iter().map(|m| m.as_ptr()).collect();

        let mut p = params!(
            CUpti_Profiler_Host_Initialize_Params,
            pSinglePassMetricSetName
        );
        p.profilerType = CUpti_ProfilerType::CUPTI_PROFILER_TYPE_PM_SAMPLING;
        p.pChipName = r.chip_c.as_ptr();
        p.pCounterAvailabilityImage = r.availability.as_ptr();
        let what = "cuptiProfilerHostInitialize";
        // SAFETY: the chip name is NUL-terminated and the availability image is the one
        // CUPTI filled for this device. Both retained.
        unsafe { call(c, c.cuptiProfilerHostInitialize, &mut p, what)? };
        if p.pHostObject.is_null() {
            bail!("cuptiProfilerHostInitialize returned no host object");
        }
        self.host = p.pHostObject;

        let mut p = params!(CUpti_Profiler_Host_ConfigAddMetrics_Params, numMetrics);
        p.pHostObject = self.host;
        p.ppMetricNames = r.metric_ptrs.as_mut_ptr();
        p.numMetrics = r.metric_ptrs.len();
        let what = "cuptiProfilerHostConfigAddMetrics";
        // SAFETY: `host` is the live host object from above. `ppMetricNames` points at
        // `numMetrics` pointers to NUL-terminated strings. Retained.
        unsafe { call(c, c.cuptiProfilerHostConfigAddMetrics, &mut p, what)? };

        let mut p = params!(
            CUpti_Profiler_Host_GetConfigImageSize_Params,
            configImageSize
        );
        p.pHostObject = self.host;
        let what = "cuptiProfilerHostGetConfigImageSize";
        // SAFETY: `host` is the live host object; CUPTI writes the size.
        unsafe { call(c, c.cuptiProfilerHostGetConfigImageSize, &mut p, what)? };
        r.config = vec![0u8; p.configImageSize];

        let mut p = params!(CUpti_Profiler_Host_GetConfigImage_Params, pConfigImage);
        p.pHostObject = self.host;
        p.configImageSize = r.config.len();
        p.pConfigImage = r.config.as_mut_ptr();
        let what = "cuptiProfilerHostGetConfigImage";
        // SAFETY: `host` is live, and the buffer has the size CUPTI asked for and passed
        // in `configImageSize`.
        unsafe { call(c, c.cuptiProfilerHostGetConfigImage, &mut p, what)? };

        let mut p = params!(CUpti_Profiler_Host_GetNumOfPasses_Params, numOfPasses);
        p.configImageSize = r.config.len();
        p.pConfigImage = r.config.as_mut_ptr();
        let what = "cuptiProfilerHostGetNumOfPasses";
        // SAFETY: the config image CUPTI just wrote, with its length.
        unsafe { call(c, c.cuptiProfilerHostGetNumOfPasses, &mut p, what)? };
        self.passes = p.numOfPasses;
        if self.passes != 1 {
            bail!(
                "metric set needs {} passes; PM sampling supports one",
                self.passes
            );
        }
        Ok(())
    }

    /// Leaves out the `optional` metrics the device can't count. CUPTI accepts a metric
    /// from the chip name alone, but a host object made with the device's availability
    /// image refuses one the device doesn't expose, as an A100 VM did NVLink and PCIe.
    /// The host API has no call that checks one metric against that image, and a failed
    /// `cuptiProfilerHostConfigAddMetrics` says nothing of the object's state after, so
    /// every try gets its own throwaway host object, destroyed after. First all of them
    /// go to one object made from the chip name alone: a refusal there means a name the
    /// chip doesn't know, such as a misspelling, and fails the open. Then each goes alone
    /// to one made with the image, and one refused there is left out (`judge`). Other
    /// metrics are never tried here, so a unit the device can't count still fails the
    /// open, with CUPTI's reason.
    fn leave_out_unavailable(&mut self, optional: &[&str]) -> Result<()> {
        let c = self.ops.cupti;
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        let probed: Vec<&CStr> = (r.metric_names.iter())
            .filter(|m| optional.iter().any(|o| o.as_bytes() == m.as_bytes()))
            .map(std::ffi::CString::as_c_str)
            .collect();
        if probed.is_empty() {
            return Ok(());
        }
        let mut left_out = Vec::new();
        let mut undestroyed = None;
        let chip_ok = match add_metrics(c, &r.chip_c, None, &probed)? {
            Added::Yes => true,
            Added::No(e) => {
                let names: Vec<_> = probed.iter().map(|m| m.to_string_lossy()).collect();
                return Err(e.context(format!(
                    "chip {} doesn't know one of the diagnostic metrics {}",
                    r.chip_c.to_string_lossy(),
                    names.join(", ")
                )));
            }
            Added::Undestroyed(e) => {
                undestroyed = Some(e);
                false
            }
        };
        for name in probed.iter().take_while(|_| undestroyed.is_none()) {
            let image = Some(r.availability.as_slice());
            let avail_ok = match add_metrics(c, &r.chip_c, image, &[name])? {
                Added::Yes => true,
                Added::No(_) => false,
                Added::Undestroyed(e) => {
                    undestroyed = Some(e);
                    break;
                }
            };
            match judge(chip_ok, avail_ok) {
                Probe::Keep => {}
                Probe::Drop => left_out.push(name.to_string_lossy().into_owned()),
                // The chip-only refusal returned above, so this can't be reached.
                Probe::Fail => bail!("{name:?} was judged unknown after the chip accepted it"),
            }
        }
        if let Some(e) = undestroyed {
            self.fail_closed(&e);
            return Err(e);
        }
        let Some(r) = self.retained.as_mut() else {
            bail!("PM sampler state was released");
        };
        r.metric_names
            .retain(|m| !left_out.iter().any(|l| l.as_bytes() == m.as_bytes()));
        self.left_out = left_out;
        Ok(())
    }
}

/// What adding metrics to a throwaway host object found.
pub(super) enum Added {
    Yes,
    /// `cuptiProfilerHostConfigAddMetrics` refused them, with CUPTI's reason.
    No(anyhow::Error),
    /// The throwaway object couldn't be destroyed, so the open fails closed.
    Undestroyed(anyhow::Error),
}

/// What to do with an optional metric, from whether a host object made from the chip
/// name alone accepted it, and whether one made with the device's availability image did.
#[derive(Debug, PartialEq)]
pub(super) enum Probe {
    Keep,
    /// The chip has the counter but this device doesn't expose it.
    Drop,
    /// The chip doesn't know the name, so it's a mistake in the table, not the device.
    Fail,
}

pub(super) fn judge(chip_ok: bool, avail_ok: bool) -> Probe {
    match (chip_ok, avail_ok) {
        (false, _) => Probe::Fail,
        (true, true) => Probe::Keep,
        (true, false) => Probe::Drop,
    }
}

/// Adds `names` to a throwaway PM sampling host object for `chip`, made with the
/// availability `image` if given, then destroys it. `Err` when the object can't be made.
pub(super) fn add_metrics(
    c: &Cupti,
    chip: &CStr,
    image: Option<&[u8]>,
    names: &[&CStr],
) -> Result<Added> {
    let mut p = params!(
        CUpti_Profiler_Host_Initialize_Params,
        pSinglePassMetricSetName
    );
    p.profilerType = CUpti_ProfilerType::CUPTI_PROFILER_TYPE_PM_SAMPLING;
    p.pChipName = chip.as_ptr();
    // Null, from `params!`, without an image: CUPTI then goes by the chip name alone.
    if let Some(image) = image {
        p.pCounterAvailabilityImage = image.as_ptr();
    }
    let what = "cuptiProfilerHostInitialize";
    // SAFETY: the chip name is NUL-terminated and the image, if any, is this device's
    // availability image. The caller retains both for the sampler's life, past this
    // object's, or leaks them with it if it can't be destroyed (`fail_closed`).
    unsafe { call(c, c.cuptiProfilerHostInitialize, &mut p, what)? };
    let scratch = p.pHostObject;
    if scratch.is_null() {
        bail!("cuptiProfilerHostInitialize returned no host object");
    }
    // CUPTI may keep the name array as long as the object, so it lives as long.
    let mut ptrs: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
    let mut p = params!(CUpti_Profiler_Host_ConfigAddMetrics_Params, numMetrics);
    p.pHostObject = scratch;
    p.ppMetricNames = ptrs.as_mut_ptr();
    p.numMetrics = ptrs.len();
    let what = "cuptiProfilerHostConfigAddMetrics";
    // SAFETY: `scratch` is the live host object just made. `ppMetricNames` points at
    // `numMetrics` pointers to NUL-terminated strings the caller retains; the array
    // outlives `scratch` or is leaked with it below.
    let added = match unsafe { call(c, c.cuptiProfilerHostConfigAddMetrics, &mut p, what) } {
        Ok(()) => Added::Yes,
        Err(e) => Added::No(e),
    };
    let mut p = params!(CUpti_Profiler_Host_Deinitialize_Params, pHostObject);
    p.pHostObject = scratch;
    let what = "cuptiProfilerHostDeinitialize";
    // SAFETY: `scratch` is live and is passed to deinitialize this once.
    if let Err(e) = unsafe { call(c, c.cuptiProfilerHostDeinitialize, &mut p, what) } {
        // As for the sampler's own host object: it may still read the name array. Nobody
        // frees it: leaking the array is the point, and the OS reclaims it when the process exits.
        std::mem::forget(ptrs);
        return Ok(Added::Undestroyed(e));
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An optional metric the chip knows but the device's image refuses is left out; one
    /// the chip doesn't know, such as a misspelling, fails the open whatever the image says.
    #[test]
    fn only_a_metric_the_chip_knows_is_left_out() {
        assert_eq!(judge(true, true), Probe::Keep);
        assert_eq!(judge(true, false), Probe::Drop);
        assert_eq!(judge(false, false), Probe::Fail);
        assert_eq!(judge(false, true), Probe::Fail);
    }
}
