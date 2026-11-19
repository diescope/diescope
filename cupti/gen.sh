#!/bin/sh
# Regenerate the CUPTI bindings. Needs bindgen-cli, libclang, and the CUDA toolkit headers.
# The output is committed so normal builds need neither CUDA nor libclang.
set -e
cd "$(dirname "$0")/.."
CUDA_INCLUDE="${CUDA_INCLUDE:-/opt/cuda/targets/x86_64-linux/include}"
bindgen cupti/wrapper.h \
    --dynamic-loading Cupti --dynamic-link-require-all \
    --allowlist-function 'cupti(GetVersion|GetResultString|DeviceGetChipName|ProfilerInitialize|ProfilerDeInitialize|ProfilerHost(Initialize|Deinitialize|ConfigAddMetrics|GetConfigImageSize|GetConfigImage|GetNumOfPasses|EvaluateToGpuValues)|PmSampling.*)' \
    --allowlist-type 'CUpti_.*' \
    --default-enum-style newtype --no-layout-tests --no-doc-comments \
    --raw-line '#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code, clippy::all)]' \
    -o src/collect/nvidia/cupti_sys.rs \
    -- -I"$CUDA_INCLUDE"
