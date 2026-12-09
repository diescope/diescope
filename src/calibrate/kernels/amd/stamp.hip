#include <hip/hip_runtime.h>

constexpr int THREADS = 1024;

// Five u64 words a block, as kernels.rs reads them; first_inv is the inverted start.
struct Stamp {
    unsigned long long cycles, ticks, place, first_inv, last;
};

struct Mark {
    long long cycles;
    unsigned long long ticks;
};

__device__ inline Mark mark_now()
{
    return {clock64(), __builtin_amdgcn_s_memrealtime()};
}

__device__ inline unsigned long long place()
{
    unsigned xcc;
    asm volatile("s_getreg_b32 %0, hwreg(HW_REG_XCC_ID)" : "=s"(xcc));
    return ((unsigned long long)(xcc & 0xF) << 32) | __smid();
}

__device__ inline void stamp_end(Stamp* s, Mark m0)
{
    asm volatile("s_waitcnt vmcnt(0)" ::: "memory");
    __syncthreads();
    Mark m1 = mark_now();
    if (threadIdx.x != 0) return;
    Stamp* b = s + blockIdx.x;
    atomicMax(&b->first_inv, ~(unsigned long long)m0.ticks);
    atomicMax(&b->last, m1.ticks);
    atomicAdd(&b->cycles, (unsigned long long)(m1.cycles - m0.cycles));
    atomicAdd(&b->ticks, m1.ticks - m0.ticks);
    b->place = place();
}
