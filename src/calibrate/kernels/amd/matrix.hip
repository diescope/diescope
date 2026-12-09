typedef _Float16 half4 __attribute__((ext_vector_type(4)));
typedef float float16v __attribute__((ext_vector_type(16)));

constexpr int MFMA_CHAINS = 4;
constexpr int MFMA_UNROLL = 8;

extern "C" __global__ void __launch_bounds__(THREADS)
    matrix_mfma(float* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp* s)
{
    __syncthreads();
    Mark m0 = mark_now();
    const _Float16 v = _Float16(0.001f * (threadIdx.x % 64));
    const half4 a = {v, v, v, v}, b = {v, v, v, v};
    float16v acc[MFMA_CHAINS];
    for (int c = 0; c < MFMA_CHAINS; c++)
        for (int k = 0; k < 16; k++) acc[c][k] = 0;
    for (int i = 0; i < iters; i++) {
#pragma unroll
        for (int u = 0; u < MFMA_UNROLL; u++)
#pragma unroll
            for (int c = 0; c < MFMA_CHAINS; c++)
                acc[c] = __builtin_amdgcn_mfma_f32_32x32x8f16(a, b, acc[c], 0, 0, 0);
    }
    float sum = 0;
    for (int c = 0; c < MFMA_CHAINS; c++)
        for (int k = 0; k < 16; k++) sum += acc[c][k];
    if (sum != sum) out[threadIdx.x] = sum;
    stamp_end(s, m0);
}
