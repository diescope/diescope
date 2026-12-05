extern "C" __global__ void __launch_bounds__(THREADS)
    hbm_copy(float* out, const float4* src, float4* dst, unsigned vecs, int iters, Stamp* s)
{
    Mark m0 = mark_now();
    const size_t n = vecs;
    for (int i = 0; i < iters; i++)
        for (size_t j = blockIdx.x * (size_t)blockDim.x + threadIdx.x; j < n;
             j += (size_t)gridDim.x * blockDim.x)
            dst[j] = src[j];
    stamp_end(s, m0);
}
