typedef int int4v __attribute__((ext_vector_type(4)));

constexpr int LDS_UNROLL = 8;

extern "C" __global__ void __launch_bounds__(THREADS)
    lds_read(int* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp* s)
{
    extern __shared__ int4v slots[];
    for (int k = 0; k < 4; k++) slots[threadIdx.x + k * THREADS] = int4v{int(threadIdx.x), k, 0, 1};
    __syncthreads();
    const unsigned addr = (unsigned)(size_t)(__attribute__((address_space(3))) int4v*)&slots[threadIdx.x];
    Mark m0 = mark_now();
    int4v x = {0, 0, 0, 0};
    for (int i = 0; i < iters; i++) {
#pragma unroll
        for (int u = 0; u < LDS_UNROLL; u++) {
            int4v r0, r1, r2, r3;
            asm volatile("ds_read_b128 %0, %4\n\t"
                         "ds_read_b128 %1, %4 offset:16384\n\t"
                         "ds_read_b128 %2, %4 offset:32768\n\t"
                         "ds_read_b128 %3, %4 offset:49152\n\t"
                         "s_waitcnt lgkmcnt(0)"
                         : "=&v"(r0), "=&v"(r1), "=&v"(r2), "=&v"(r3)
                         : "v"(addr)
                         : "memory");
            x ^= r0;
        }
    }
    if (x.x == -1) out[threadIdx.x] = x.y;
    stamp_end(s, m0);
}
