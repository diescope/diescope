use super::*;

/// The real CUPTI.
pub(crate) struct Real {
    pub(super) cupti: &'static Cupti,
    limits: Limits,
}

impl Real {
    pub(super) fn new(cupti: &'static Cupti, max_samples: u32) -> Result<Self> {
        let limits = run_limits(
            |k| std::env::var(k).ok(),
            Limits {
                max_samples,
                ..Limits::default()
            },
        )?;
        Ok(Real { cupti, limits })
    }
}

impl PmSampler<Real> {
    /// Samples the counter data image holds, as configured.
    pub(crate) fn image_samples(&self) -> u32 {
        self.ops.limits.max_samples
    }

    /// Notes that hold for the sampler's life: the sys clock trigger, when the chip
    /// needs it, and a hardware buffer set by `env::CUPTI_HW_BUFFER_MB`.
    pub(crate) fn static_notes(&self) -> Vec<String> {
        let mb = self.ops.limits.hw_buffer_bytes >> 20;
        let buffer = (mb != HW_BUFFER_MB).then(|| {
            format!(
                "PM sampling hardware buffer set to {mb} MB by {} (default {HW_BUFFER_MB} MB)",
                env::CUPTI_HW_BUFFER_MB
            )
        });
        self.trigger.note().into_iter().chain(buffer).collect()
    }

    /// Image fills and untimed samples since the last call; the counts restart.
    pub(crate) fn take_timing(&mut self) -> TimingLost {
        std::mem::take(&mut self.timing_lost)
    }

    /// Notes a reader of the results should see: the image filling since the last call.
    /// The fill counts restart.
    pub(crate) fn take_notes(&mut self) -> Vec<String> {
        let room = self.ops.limits.max_samples;
        std::mem::take(&mut self.timing_lost)
            .note(Some(room))
            .into_iter()
            .collect()
    }
}

impl<O: Ops> PmSampler<O> {
    /// The image-fill note for the samples drained since the last call. Counts restart.
    #[cfg(test)]
    pub(super) fn take_timing_note(&mut self) -> Option<String> {
        std::mem::take(&mut self.timing_lost).note(None)
    }
}

impl Ops for Real {
    fn enable(&self, device: usize) -> Result<SamplerObject> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_Enable_Params, pPmSamplingObject);
        p.deviceIndex = device;
        // SAFETY: no pointers set; CUPTI writes the sampler object.
        unsafe { call(c, c.cuptiPmSamplingEnable, &mut p, "cuptiPmSamplingEnable") }?;
        if p.pPmSamplingObject.is_null() {
            bail!("cuptiPmSamplingEnable returned no sampler");
        }
        Ok(p.pPmSamplingObject)
    }

    unsafe fn set_config(
        &self,
        sampler: SamplerObject,
        config: &[u8],
        trigger: Trigger,
    ) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_SetConfig_Params, hwBufferAppendMode);
        p.pPmSamplingObject = sampler;
        p.configSize = config.len();
        p.pConfig = config.as_ptr();
        p.hardwareBufferSize = self.limits.hw_buffer_bytes;
        (p.samplingInterval, p.triggerMode) = match trigger {
            Trigger::Time { ns } => (
                ns,
                CUpti_PmSampling_TriggerMode::CUPTI_PM_SAMPLING_TRIGGER_MODE_GPU_TIME_INTERVAL,
            ),
            Trigger::SysClock { clocks } => (
                clocks,
                CUpti_PmSampling_TriggerMode::CUPTI_PM_SAMPLING_TRIGGER_MODE_GPU_SYSCLK_INTERVAL,
            ),
        };
        p.hwBufferAppendMode =
            CUpti_PmSampling_HardwareBuffer_AppendMode::CUPTI_PM_SAMPLING_HARDWARE_BUFFER_APPEND_MODE_KEEP_OLDEST;
        // SAFETY: `sampler` is live and `config` outlives it (the trait's contract); it is
        // passed with its length.
        unsafe {
            call(
                c,
                c.cuptiPmSamplingSetConfig,
                &mut p,
                "cuptiPmSamplingSetConfig",
            )
        }
    }

    unsafe fn counter_data_size(
        &self,
        sampler: SamplerObject,
        metrics: &mut [*const c_char],
    ) -> Result<usize> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_GetCounterDataSize_Params, counterDataSize);
        p.pPmSamplingObject = sampler;
        p.pMetricNames = metrics.as_mut_ptr();
        p.numMetrics = metrics.len();
        p.maxSamples = self.limits.max_samples;
        let what = "cuptiPmSamplingGetCounterDataSize";
        // SAFETY: `sampler` is live; `metrics` holds `numMetrics` pointers to
        // NUL-terminated strings, all outliving the sampler (the trait's contract).
        unsafe { call(c, c.cuptiPmSamplingGetCounterDataSize, &mut p, what) }?;
        Ok(p.counterDataSize)
    }

    unsafe fn init_counter_data(&self, sampler: SamplerObject, data: &mut [u8]) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(
            CUpti_PmSampling_CounterDataImage_Initialize_Params,
            pCounterData
        );
        p.pPmSamplingObject = sampler;
        p.counterDataSize = data.len();
        p.pCounterData = data.as_mut_ptr();
        let what = "cuptiPmSamplingCounterDataImageInitialize";
        // SAFETY: `sampler` is live; `data` is passed with its length.
        unsafe { call(c, c.cuptiPmSamplingCounterDataImageInitialize, &mut p, what) }
    }

    unsafe fn start(&self, sampler: SamplerObject) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_Start_Params, pPmSamplingObject);
        p.pPmSamplingObject = sampler;
        // SAFETY: `sampler` is live.
        unsafe { call(c, c.cuptiPmSamplingStart, &mut p, "cuptiPmSamplingStart") }
    }

    unsafe fn stop(&self, sampler: SamplerObject) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_Stop_Params, pPmSamplingObject);
        p.pPmSamplingObject = sampler;
        // SAFETY: `sampler` is live.
        unsafe { call(c, c.cuptiPmSamplingStop, &mut p, "cuptiPmSamplingStop") }
    }

    unsafe fn disable(&self, sampler: SamplerObject) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_Disable_Params, pPmSamplingObject);
        p.pPmSamplingObject = sampler;
        // SAFETY: `sampler` is live and is passed to disable this once.
        unsafe {
            call(
                c,
                c.cuptiPmSamplingDisable,
                &mut p,
                "cuptiPmSamplingDisable",
            )
        }
    }

    unsafe fn decode(&self, sampler: SamplerObject, data: &mut [u8]) -> Result<Decoded> {
        let c = self.cupti;
        let mut p = params!(CUpti_PmSampling_DecodeData_Params, overflow);
        p.pPmSamplingObject = sampler;
        p.pCounterDataImage = data.as_mut_ptr();
        p.counterDataImageSize = data.len();
        let what = "cuptiPmSamplingDecodeData";
        // SAFETY: `sampler` is live; `data` was initialized for it and is passed with its
        // length.
        unsafe { call(c, c.cuptiPmSamplingDecodeData, &mut p, what) }?;
        Ok(decoded(p.overflow, p.decodeStopReason))
    }

    fn completed(&self, data: &[u8]) -> Result<usize> {
        let c = self.cupti;
        let mut p = params!(
            CUpti_PmSampling_GetCounterDataInfo_Params,
            numCompletedSamples
        );
        p.pCounterDataImage = data.as_ptr();
        p.counterDataImageSize = data.len();
        let what = "cuptiPmSamplingGetCounterDataInfo";
        // SAFETY: CUPTI only reads `data`, passed with its length, during the call.
        unsafe { call(c, c.cuptiPmSamplingGetCounterDataInfo, &mut p, what) }?;
        Ok(p.numCompletedSamples)
    }

    unsafe fn sample(
        &self,
        sampler: SamplerObject,
        host: HostObject,
        data: &[u8],
        index: usize,
        metrics: &[*const c_char],
    ) -> Result<Sample> {
        let c = self.cupti;
        let mut p = params!(
            CUpti_PmSampling_CounterData_GetSampleInfo_Params,
            endTimestamp
        );
        p.pPmSamplingObject = sampler;
        p.pCounterDataImage = data.as_ptr();
        p.counterDataImageSize = data.len();
        p.sampleIndex = index;
        let what = "cuptiPmSamplingCounterDataGetSampleInfo";
        // SAFETY: `sampler` is live; `data` is passed with its length, and `index` is
        // below its completed count (the trait's contract).
        unsafe { call(c, c.cuptiPmSamplingCounterDataGetSampleInfo, &mut p, what)? };

        // CUPTI takes the names as a mutable array, so it gets its own copy.
        let mut names = metrics.to_vec();
        let mut values = vec![0f64; names.len()];
        let mut e = params!(
            CUpti_Profiler_Host_EvaluateToGpuValues_Params,
            pMetricValues
        );
        e.pHostObject = host;
        e.pCounterDataImage = data.as_ptr();
        e.counterDataImageSize = data.len();
        e.rangeIndex = index;
        e.ppMetricNames = names.as_mut_ptr();
        e.numMetrics = names.len();
        e.pMetricValues = values.as_mut_ptr();
        let what = "cuptiProfilerHostEvaluateToGpuValues";
        // SAFETY: `host` is live. `ppMetricNames` points at `numMetrics` pointers to
        // NUL-terminated strings, and `pMetricValues` has room for `numMetrics` values.
        // Both live until after the call.
        unsafe { call(c, c.cuptiProfilerHostEvaluateToGpuValues, &mut e, what)? };
        Ok(Sample {
            start_ns: p.startTimestamp,
            end_ns: p.endTimestamp,
            values,
        })
    }

    unsafe fn host_deinit(&self, host: HostObject) -> Result<()> {
        let c = self.cupti;
        let mut p = params!(CUpti_Profiler_Host_Deinitialize_Params, pHostObject);
        p.pHostObject = host;
        let what = "cuptiProfilerHostDeinitialize";
        // SAFETY: `host` is live and is passed to deinitialize this once.
        unsafe { call(c, c.cuptiProfilerHostDeinitialize, &mut p, what) }
    }
}
