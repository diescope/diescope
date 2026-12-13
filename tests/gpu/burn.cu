// Known GPU loads for tests/gpu.rs. Each one has an answer worked out without the chip
// counters: what the program executed, over the cycles the SM's own counter says passed.
//
//   burn MODE SECONDS [DEVICE]
//
//   fma    FP32 fused multiply-adds on every SM.
//   int    Integer logic (LOP3) on every SM.
//   wmma   Tensor-core matrix multiplies from registers on every SM.
//   lds    Shared-memory loads without bank conflicts on every SM.
//   lds128 128-bit shared-memory loads without bank conflicts on every SM.
//   copy   Device-to-device copy of two big buffers.
//   l2     Reads, over and over, of a buffer that fits in L2.
//   tiny   One warp spinning. nvidia-smi reads busy, the chip is nearly idle.
//   duty   fma for 100 ms, then idle for 100 ms.
//   idle   No kernels.
//
// Lines on stdout that start with "expect" give the answer, one number each.
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <thread>
#include <vector>

#include <cuda_fp16.h>
#include <cuda_runtime.h>
#include <mma.h>

using namespace nvcuda;

#define CHECK(x)                                                                         \
    do {                                                                                 \
        cudaError_t e = (x);                                                             \
        if (e != cudaSuccess) {                                                          \
            fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, cudaGetErrorString(e));   \
            exit(1);                                                                     \
        }                                                                                \
    } while (0)

constexpr int MAX_SMS = 512;

// What each SM did: the first cycle any warp started, the last cycle any warp ended, and
// how many warp instructions of the kind under test its warps executed.
struct SmStat {
    unsigned long long start, end, ops;
};
__device__ SmStat g_stat[MAX_SMS];

__device__ __forceinline__ unsigned smid() {
    unsigned r;
    asm volatile("mov.u32 %0, %%smid;" : "=r"(r));
    return r;
}

__device__ __forceinline__ unsigned long long globaltimer() {
    unsigned long long t;
    asm volatile("mov.u64 %0, %%globaltimer;" : "=l"(t));
    return t;
}

__device__ void record(unsigned long long c0, unsigned long long c1, unsigned long long ops) {
    if ((threadIdx.x & 31) != 0) return;
    SmStat *s = &g_stat[smid()];
    atomicMin(&s->start, c0);
    atomicMax(&s->end, c1);
    atomicAdd(&s->ops, ops);
}

// Eight independent FMA chains per thread, unrolled so the loop's own instructions are a
// small share of the issue slots.
__global__ void fma_kernel(unsigned long long run_ns, float *out) {
    float a0 = threadIdx.x, a1 = a0 + 1, a2 = a0 + 2, a3 = a0 + 3;
    float a4 = a0 + 4, a5 = a0 + 5, a6 = a0 + 6, a7 = a0 + 7;
    const float b = 1.0000001f, c = 0.0000001f;
    unsigned long long iters = 0;
    unsigned long long t0 = globaltimer(), c0 = clock64();
    do {
#pragma unroll 16
        for (int i = 0; i < 1024; i++) {
            a0 = fmaf(a0, b, c); a1 = fmaf(a1, b, c); a2 = fmaf(a2, b, c); a3 = fmaf(a3, b, c);
            a4 = fmaf(a4, b, c); a5 = fmaf(a5, b, c); a6 = fmaf(a6, b, c); a7 = fmaf(a7, b, c);
        }
        iters += 1024;
    } while (globaltimer() - t0 < run_ns);
    record(c0, clock64(), iters * 8);
    if (a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7 == 12345.678f) out[0] = a0;
}

// LOP3 through inline PTX, so each one stays one ALU instruction.
__global__ void int_kernel(unsigned long long run_ns, unsigned *out) {
    unsigned x0 = threadIdx.x, x1 = x0 + 1, x2 = x0 + 2, x3 = x0 + 3;
    unsigned x4 = x0 + 4, x5 = x0 + 5, x6 = x0 + 6, x7 = x0 + 7;
    const unsigned y = 0x9e3779b9u, z = 0x85ebca6bu;
    unsigned long long iters = 0;
    unsigned long long t0 = globaltimer(), c0 = clock64();
    do {
#pragma unroll 16
        for (int i = 0; i < 1024; i++) {
#define L(x) asm volatile("lop3.b32 %0, %0, %1, %2, 0x96;" : "+r"(x) : "r"(y), "r"(z))
            L(x0); L(x1); L(x2); L(x3); L(x4); L(x5); L(x6); L(x7);
#undef L
        }
        iters += 1024;
    } while (globaltimer() - t0 < run_ns);
    record(c0, clock64(), iters * 8);
    if (x0 + x1 + x2 + x3 + x4 + x5 + x6 + x7 == 12345u) out[0] = x0;
}

// 16x16x16 half-precision multiplies accumulated in float, four independent accumulators.
// The matrices come from memory and every accumulator element is read at the end, so the
// compiler can't see that part of the work is redundant or dead and skip it.
__global__ void wmma_kernel(unsigned long long run_ns, float *out, const half *mats) {
    wmma::fragment<wmma::matrix_a, 16, 16, 16, half, wmma::row_major> a;
    wmma::fragment<wmma::matrix_b, 16, 16, 16, half, wmma::col_major> b;
    wmma::fragment<wmma::accumulator, 16, 16, 16, float> d0, d1, d2, d3;
    wmma::load_matrix_sync(a, mats, 16);
    wmma::load_matrix_sync(b, mats + 256, 16);
    wmma::fill_fragment(d0, 0.0f);
    wmma::fill_fragment(d1, 0.0f);
    wmma::fill_fragment(d2, 0.0f);
    wmma::fill_fragment(d3, 0.0f);
    unsigned long long iters = 0;
    unsigned long long t0 = globaltimer(), c0 = clock64();
    do {
#pragma unroll 1
        for (int i = 0; i < 256; i++) {
            wmma::mma_sync(d0, a, b, d0);
            wmma::mma_sync(d1, a, b, d1);
            wmma::mma_sync(d2, a, b, d2);
            wmma::mma_sync(d3, a, b, d3);
        }
        iters += 256 * 4;
    } while (globaltimer() - t0 < run_ns);
    record(c0, clock64(), iters);
    float s = 0;
    for (int i = 0; i < d0.num_elements; i++) s += d0.x[i] + d1.x[i] + d2.x[i] + d3.x[i];
    if (s == 12345.678f) out[0] = s;
}

// Eight shared-memory loads per thread per trip, at addresses that don't share banks within
// a warp. They are volatile in PTX, or the loads are the same every trip and get hoisted.
__global__ void lds_kernel(unsigned long long run_ns, unsigned *out) {
    __shared__ unsigned buf[1024];
    for (int i = threadIdx.x; i < 1024; i += blockDim.x) buf[i] = i;
    __syncthreads();
    unsigned base = (unsigned)__cvta_generic_to_shared(buf) + (threadIdx.x & 31) * 4;
    unsigned v0 = 0, v1 = 0, v2 = 0, v3 = 0, v4 = 0, v5 = 0, v6 = 0, v7 = 0;
    unsigned long long iters = 0;
    unsigned long long t0 = globaltimer(), c0 = clock64();
    do {
#pragma unroll 8
        for (int i = 0; i < 1024; i++) {
#define LD(v, off) asm volatile("ld.volatile.shared.u32 %0, [%1+" #off "];" : "=r"(v) : "r"(base))
            LD(v0, 0); LD(v1, 128); LD(v2, 256); LD(v3, 384);
            LD(v4, 512); LD(v5, 640); LD(v6, 768); LD(v7, 896);
#undef LD
        }
        iters += 1024;
    } while (globaltimer() - t0 < run_ns);
    record(c0, clock64(), iters * 8);
    if (v0 + v1 + v2 + v3 + v4 + v5 + v6 + v7 == 12345u) out[0] = v0;
}

// Eight 128-bit shared-memory loads per thread per trip, without bank conflicts. A warp's
// load moves 512 bytes, four times a 32-bit one's, so the L1 data path that returns them is
// full while the load/store pipe that issues them isn't.
__global__ void lds128_kernel(unsigned long long run_ns, unsigned *out) {
    __shared__ uint4 buf[256];
    for (int i = threadIdx.x; i < 256; i += blockDim.x) buf[i] = make_uint4(i, i, i, i);
    __syncthreads();
    unsigned base = (unsigned)__cvta_generic_to_shared(buf) + (threadIdx.x & 31) * 16;
    unsigned v = 0, w = 0;
    unsigned long long iters = 0;
    unsigned long long t0 = globaltimer(), c0 = clock64();
    do {
#pragma unroll 8
        for (int i = 0; i < 1024; i++) {
#define LD(off)                                                                          \
    {                                                                                    \
        unsigned a, b, c, d;                                                             \
        asm volatile("ld.volatile.shared.v4.u32 {%0,%1,%2,%3}, [%4+" #off "];"           \
                     : "=r"(a), "=r"(b), "=r"(c), "=r"(d)                                \
                     : "r"(base));                                                       \
        v ^= a ^ b;                                                                      \
        w ^= c ^ d;                                                                      \
    }
            LD(0); LD(512); LD(1024); LD(1536); LD(2048); LD(2560); LD(3072); LD(3584);
#undef LD
        }
        iters += 1024;
    } while (globaltimer() - t0 < run_ns);
    record(c0, clock64(), iters * 8);
    if ((v ^ w) == 12345u) out[0] = v;
}

__global__ void copy_kernel(const float4 *src, float4 *dst, size_t n) {
    for (size_t i = blockIdx.x * (size_t)blockDim.x + threadIdx.x; i < n;
         i += (size_t)gridDim.x * blockDim.x) {
        dst[i] = src[i];
    }
}

// Reads that skip L1, from a buffer that stays in L2.
__global__ void l2_kernel(const float4 *src, size_t n, unsigned long long run_ns, float *out) {
    float4 acc = make_float4(0, 0, 0, 0);
    unsigned long long t0 = globaltimer();
    do {
        for (size_t i = blockIdx.x * (size_t)blockDim.x + threadIdx.x; i < n;
             i += (size_t)gridDim.x * blockDim.x) {
            float4 v = __ldcg(&src[i]);
            acc.x += v.x; acc.y += v.y; acc.z += v.z; acc.w += v.w;
        }
    } while (globaltimer() - t0 < run_ns);
    if (acc.x + acc.y + acc.z + acc.w == 12345.678f) out[0] = acc.x;
}

__global__ void spin_kernel(unsigned long long run_ns, float *out) {
    unsigned long long t0 = globaltimer();
    while (globaltimer() - t0 < run_ns) {}
    if (threadIdx.x == 0 && run_ns == 0) out[0] = 1;
}

static double now_s() {
    using namespace std::chrono;
    return duration<double>(steady_clock::now().time_since_epoch()).count();
}

// Warp FMAs one SM's FP32 pipes finish per cycle: 128 lanes on Ampere GA10x, Ada, Hopper
// and Blackwell, 64 on Turing and GA100.
static int fma_warps_per_cycle(const cudaDeviceProp &p) {
    bool wide = (p.major == 8 && p.minor != 0) || p.major >= 9;
    return wide ? 4 : 2;
}

// Warp ALU instructions one SM finishes per cycle: 128 lanes on cc 12.x, 64 elsewhere.
static int alu_warps_per_cycle(const cudaDeviceProp &p) {
    return p.major >= 12 ? 4 : 2;
}

// Bytes one SM's L1 data path returns per cycle: what 64- and 128-bit shared-memory loads
// reach on a Tesla T4 (Turing) and an RTX A5500 (Ampere GA102).
static int l1_bytes_per_cycle(const cudaDeviceProp &p) {
    return p.major == 7 ? 64 : 128;
}

// What the SMs' own cycle counters and instruction counts say, over the SMs that ran.
struct SmSummary {
    double ops_per_cycle_sm; // warp instructions per cycle per SM, averaged over SMs
    double clock_mhz;        // cycles over the time a warp ran
};

static SmSummary summarize(double seconds) {
    std::vector<SmStat> s(MAX_SMS);
    CHECK(cudaMemcpyFromSymbol(s.data(), g_stat, sizeof(SmStat) * MAX_SMS));
    double rate = 0, cycles = 0;
    int n = 0;
    for (auto &x : s) {
        if (x.end <= x.start || x.ops == 0) continue;
        double c = (double)(x.end - x.start);
        rate += (double)x.ops / c;
        cycles += c;
        n++;
    }
    SmSummary r{};
    if (n) {
        r.ops_per_cycle_sm = rate / n;
        r.clock_mhz = cycles / n / seconds / 1e6;
    }
    return r;
}

static void reset_stats() {
    std::vector<SmStat> init(MAX_SMS, SmStat{~0ULL, 0, 0});
    CHECK(cudaMemcpyToSymbol(g_stat, init.data(), sizeof(SmStat) * MAX_SMS));
}

// One resident wave of 256-thread blocks, so every warp starts together.
template <class K>
static int one_wave(K kernel, int sms) {
    int per_sm = 0;
    CHECK(cudaOccupancyMaxActiveBlocksPerMultiprocessor(&per_sm, kernel, 256, 0));
    return sms * per_sm;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: burn fma|int|wmma|lds|lds128|copy|l2|tiny|duty|idle SECONDS [DEVICE]\n");
        return 2;
    }
    const char *mode = argv[1];
    double seconds = atof(argv[2]);
    int device = argc > 3 ? atoi(argv[3]) : 0;
    CHECK(cudaSetDevice(device));
    cudaDeviceProp p;
    CHECK(cudaGetDeviceProperties(&p, device));
    int sms = p.multiProcessorCount;
    fprintf(stderr, "burn: %s on device %d (%s, cc %d.%d, %d SMs), %.1f s\n", mode, device,
            p.name, p.major, p.minor, sms, seconds);

    float *out;
    CHECK(cudaMalloc(&out, 4096));
    reset_stats();
    unsigned long long run_ns = (unsigned long long)(seconds * 1e9);
    double begin = now_s();

    if (!strcmp(mode, "fma")) {
        fma_kernel<<<one_wave(fma_kernel, sms), 256>>>(run_ns, out);
        CHECK(cudaDeviceSynchronize());
        SmSummary r = summarize(seconds);
        printf("expect fp32_pct %.1f\n", r.ops_per_cycle_sm / fma_warps_per_cycle(p) * 100);
    } else if (!strcmp(mode, "int")) {
        int_kernel<<<one_wave(int_kernel, sms), 256>>>(run_ns, (unsigned *)out);
        CHECK(cudaDeviceSynchronize());
        SmSummary r = summarize(seconds);
        printf("expect int_logic_pct %.1f\n", r.ops_per_cycle_sm / alu_warps_per_cycle(p) * 100);
    } else if (!strcmp(mode, "wmma")) {
        std::vector<half> host(512);
        for (int i = 0; i < 512; i++) host[i] = __float2half(((i * 37) % 101 - 50) * 0.0002f);
        half *mats;
        CHECK(cudaMalloc(&mats, sizeof(half) * 512));
        CHECK(cudaMemcpy(mats, host.data(), sizeof(half) * 512, cudaMemcpyHostToDevice));
        wmma_kernel<<<one_wave(wmma_kernel, sms), 256>>>(run_ns, out, mats);
        CHECK(cudaDeviceSynchronize());
        SmSummary r = summarize(seconds);
        // Each 16x16x16 multiply is 4096 multiply-adds.
        printf("expect tensor_fma_per_cycle_sm %.1f\n", r.ops_per_cycle_sm * 4096);
    } else if (!strcmp(mode, "lds")) {
        lds_kernel<<<one_wave(lds_kernel, sms), 256>>>(run_ns, (unsigned *)out);
        CHECK(cudaDeviceSynchronize());
        SmSummary r = summarize(seconds);
        printf("expect lsu_warp_instr_per_cycle_sm %.3f\n", r.ops_per_cycle_sm);
    } else if (!strcmp(mode, "lds128")) {
        lds128_kernel<<<one_wave(lds128_kernel, sms), 256>>>(run_ns, (unsigned *)out);
        CHECK(cudaDeviceSynchronize());
        SmSummary r = summarize(seconds);
        // Each warp load moves 32 lanes of 16 bytes.
        printf("expect l1_pct %.1f\n", r.ops_per_cycle_sm * 512 / l1_bytes_per_cycle(p) * 100);
    } else if (!strcmp(mode, "copy")) {
        size_t bytes = (size_t)512 << 20;
        float4 *src, *dst;
        CHECK(cudaMalloc(&src, bytes));
        CHECK(cudaMalloc(&dst, bytes));
        CHECK(cudaMemset(src, 1, bytes));
        double moved = 0;
        double t0 = now_s();
        while (now_s() < begin + seconds) {
            copy_kernel<<<sms * 8, 256>>>(src, dst, bytes / sizeof(float4));
            CHECK(cudaDeviceSynchronize());
            moved += 2.0 * bytes; // read plus write
        }
        printf("expect dram_gbps %.1f\n", moved / (now_s() - t0) / 1e9);
    } else if (!strcmp(mode, "l2")) {
        size_t bytes = (size_t)2 << 20; // fits the smallest L2 here, a T4's 4 MB
        float4 *src;
        CHECK(cudaMalloc(&src, bytes));
        CHECK(cudaMemset(src, 1, bytes));
        l2_kernel<<<one_wave(l2_kernel, sms), 256>>>(src, bytes / sizeof(float4), run_ns, out);
        CHECK(cudaDeviceSynchronize());
    } else if (!strcmp(mode, "tiny")) {
        while (now_s() < begin + seconds) {
            spin_kernel<<<1, 32>>>(100ULL * 1000 * 1000, out);
            CHECK(cudaDeviceSynchronize());
        }
    } else if (!strcmp(mode, "duty")) {
        while (now_s() < begin + seconds) {
            fma_kernel<<<one_wave(fma_kernel, sms), 256>>>(100ULL * 1000 * 1000, out);
            CHECK(cudaDeviceSynchronize());
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
    } else if (!strcmp(mode, "idle")) {
        std::this_thread::sleep_for(std::chrono::duration<double>(seconds));
    } else {
        fprintf(stderr, "unknown mode %s\n", mode);
        return 2;
    }
    CHECK(cudaDeviceSynchronize());
    return 0;
}
