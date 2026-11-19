// cuBLAS matrix multiplies, the load a framework puts on a GPU, for checking the Tensor and
// FP32 readings by hand. Not run by the tests: it needs cuBLAS, and the peak it's compared
// with differs between products of one architecture.
//
//   gemm fp16|tf32|fp32 SECONDS [DEVICE]
//
// fp16 multiplies half-precision matrices with float accumulation on the tensor cores, tf32
// does the same with float matrices on Ampere and later, and fp32 is plain SGEMM on the FP32
// pipes. The last lines on stdout give the throughput while the multiplies ran and the SM
// clock over that time, read by one warp from the SM's cycle counter against the global
// timer: NVML's clock reading can be far from it on a power-capped GPU.
//
//   nvcc -O2 -std=c++17 -arch=native tests/gpu/gemm.cu -o gemm -lcublas
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>

#include <cublas_v2.h>
#include <cuda_fp16.h>
#include <cuda_runtime.h>

#define CHECK(x)                                                                         \
    do {                                                                                 \
        cudaError_t e = (x);                                                             \
        if (e != cudaSuccess) {                                                          \
            fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, cudaGetErrorString(e));   \
            exit(1);                                                                     \
        }                                                                                \
    } while (0)
#define CHECK_BLAS(x)                                                                    \
    do {                                                                                 \
        cublasStatus_t e = (x);                                                          \
        if (e != CUBLAS_STATUS_SUCCESS) {                                                \
            fprintf(stderr, "%s:%d: cuBLAS status %d\n", __FILE__, __LINE__, (int)e);    \
            exit(1);                                                                     \
        }                                                                                \
    } while (0)

// Reads the SM's cycle counter against the global timer every 100 ms until told to stop,
// and leaves each reading, in MHz, for the host. One thread takes almost nothing from the
// SM it sits on.
__global__ void clock_probe(volatile int *stop, volatile double *mhz, int max) {
    unsigned long long g0, g1;
    asm volatile("mov.u64 %0, %%globaltimer;" : "=l"(g0));
    unsigned long long c0 = clock64();
    int k = 0;
    while (!*stop && k < max) {
        asm volatile("mov.u64 %0, %%globaltimer;" : "=l"(g1));
        if (g1 - g0 >= 100000000ULL) {
            unsigned long long c1 = clock64();
            mhz[k++] = (double)(c1 - c0) / (double)(g1 - g0) * 1e3;
            g0 = g1;
            c0 = c1;
        }
    }
    mhz[max] = k;
}

static double now_s() {
    using namespace std::chrono;
    return duration<double>(steady_clock::now().time_since_epoch()).count();
}

int main(int argc, char **argv) {
    if (argc < 3 || (strcmp(argv[1], "fp16") && strcmp(argv[1], "tf32") && strcmp(argv[1], "fp32"))) {
        fprintf(stderr, "usage: gemm fp16|tf32|fp32 SECONDS [DEVICE]\n");
        return 2;
    }
    const char *mode = argv[1];
    double seconds = atof(argv[2]);
    int device = argc > 3 ? atoi(argv[3]) : 0;
    CHECK(cudaSetDevice(device));
    cudaDeviceProp p;
    CHECK(cudaGetDeviceProperties(&p, device));

    const int n = 8192;
    bool half_in = !strcmp(mode, "fp16");
    size_t bytes = (size_t)n * n * (half_in ? 2 : 4);
    void *a, *b, *c;
    CHECK(cudaMalloc(&a, bytes));
    CHECK(cudaMalloc(&b, bytes));
    CHECK(cudaMalloc(&c, bytes));
    // 0x3c in every byte is a small finite number as a half and as a float.
    CHECK(cudaMemset(a, 0x3c, bytes));
    CHECK(cudaMemset(b, 0x3c, bytes));
    CHECK(cudaMemset(c, 0, bytes));
    cublasHandle_t h;
    CHECK_BLAS(cublasCreate(&h));
    cudaDataType_t type = half_in ? CUDA_R_16F : CUDA_R_32F;
    cublasComputeType_t compute =
        !strcmp(mode, "tf32") ? CUBLAS_COMPUTE_32F_FAST_TF32 : CUBLAS_COMPUTE_32F;
    const float alpha = 1.0f, beta = 0.0f;
    auto gemm = [&]() {
        CHECK_BLAS(cublasGemmEx(h, CUBLAS_OP_N, CUBLAS_OP_N, n, n, n, &alpha, a, type, n, b,
                                type, n, &beta, c, type, n, compute, CUBLAS_GEMM_DEFAULT));
    };
    fprintf(stderr, "gemm: %s %dx%dx%d on device %d (%s, cc %d.%d, %d SMs), %.1f s\n", mode, n,
            n, n, device, p.name, p.major, p.minor, p.multiProcessorCount, seconds);
    gemm();
    CHECK(cudaDeviceSynchronize());

    const int max_reads = 4096;
    int *stop;
    double *mhz;
    CHECK(cudaHostAlloc(&stop, sizeof(int), cudaHostAllocMapped));
    CHECK(cudaHostAlloc(&mhz, sizeof(double) * (max_reads + 1), cudaHostAllocMapped));
    *stop = 0;
    int *dev_stop;
    double *dev_mhz;
    CHECK(cudaHostGetDevicePointer(&dev_stop, stop, 0));
    CHECK(cudaHostGetDevicePointer(&dev_mhz, mhz, 0));
    // Non-blocking, so the probe runs beside the multiplies on the default stream.
    cudaStream_t side;
    CHECK(cudaStreamCreateWithFlags(&side, cudaStreamNonBlocking));
    clock_probe<<<1, 1, 0, side>>>(dev_stop, dev_mhz, max_reads);

    cudaEvent_t e0, e1;
    CHECK(cudaEventCreate(&e0));
    CHECK(cudaEventCreate(&e1));
    double begin = now_s(), flops = 0, gpu_s = 0;
    while (now_s() < begin + seconds) {
        CHECK(cudaEventRecord(e0));
        for (int i = 0; i < 4; i++) gemm();
        CHECK(cudaEventRecord(e1));
        CHECK(cudaEventSynchronize(e1));
        float ms;
        CHECK(cudaEventElapsedTime(&ms, e0, e1));
        gpu_s += ms / 1e3;
        flops += 4 * 2.0 * n * n * (double)n;
    }
    *stop = 1;
    CHECK(cudaStreamSynchronize(side));
    int reads = (int)mhz[max_reads];
    double sum = 0;
    for (int i = 0; i < reads; i++) sum += mhz[i];
    printf("expect gemm_tflops %.1f\n", flops / gpu_s / 1e12);
    printf("expect clock_mhz %.1f\n", reads ? sum / reads : 0.0);
    return 0;
}
