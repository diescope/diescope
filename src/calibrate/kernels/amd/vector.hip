constexpr int CHAINS = 8;
constexpr int UNROLL = 32;

extern "C" __global__ void __launch_bounds__(THREADS)
    vector_fma(float* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp* s)
{
    __syncthreads();
    Mark m0 = mark_now();
    float x[CHAINS];
    for (int c = 0; c < CHAINS; c++) x[c] = threadIdx.x + c;
    const float m = 0.999999f, a = 0.001f;
    for (int i = 0; i < iters; i++) {
#pragma unroll
        for (int u = 0; u < UNROLL; u++)
#pragma unroll
            for (int c = 0; c < CHAINS; c++)
                asm("v_fma_f32 %0, %0, %1, %2" : "+v"(x[c]) : "v"(m), "v"(a));
    }
    float sum = 0;
    for (int c = 0; c < CHAINS; c++) sum += x[c];
    if (sum != sum) out[threadIdx.x] = sum;
    stamp_end(s, m0);
}
