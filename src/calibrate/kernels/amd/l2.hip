// sc0 loads skip the vector L1 and stay in L2; sc1 would go past a multi-XCD L2.
constexpr int L2_UNROLL = 8;

extern "C" __global__ void __launch_bounds__(THREADS)
    l2_read(float* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp* s)
{
    const float4* base = src + (size_t)blockIdx.x * 4 * THREADS + threadIdx.x;
    const float4 *p0 = base, *p1 = base + THREADS, *p2 = base + 2 * THREADS, *p3 = base + 3 * THREADS;
    __syncthreads();
    Mark m0 = mark_now();
    float4 acc = {0, 0, 0, 0};
    for (int i = 0; i < iters; i++) {
#pragma unroll
        for (int u = 0; u < L2_UNROLL; u++) {
            float4 r0, r1, r2, r3;
            asm volatile("global_load_dwordx4 %0, %4, off sc0\n\t"
                         "global_load_dwordx4 %1, %5, off sc0\n\t"
                         "global_load_dwordx4 %2, %6, off sc0\n\t"
                         "global_load_dwordx4 %3, %7, off sc0\n\t"
                         "s_waitcnt vmcnt(0)"
                         : "=&v"(r0), "=&v"(r1), "=&v"(r2), "=&v"(r3)
                         : "v"(p0), "v"(p1), "v"(p2), "v"(p3)
                         : "memory");
            acc.x += r0.x + r1.x + r2.x + r3.x;
        }
    }
    if (acc.x != acc.x) out[threadIdx.x] = acc.x;
    stamp_end(s, m0);
}
