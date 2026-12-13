#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

static NSString *const kSource = @"#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "kernel void spin(device float *out [[buffer(0)]],\n"
    "                 uint id [[thread_position_in_grid]]) {\n"
    "    float a = id;\n"
    "    for (uint i = 0; i < 4096; i++) { a = fma(a, 0.9999f, 0.0001f); }\n"
    "    out[id] = a;\n"
    "}\n";

// Codes read by Load::why in xctrace.rs: 0 ok, 1 no device, 2 kernel, 3 pipeline,
// 4 exception, 5 command buffer or encoder, 6 GPU error, 7 a dispatch timed out.
static int run(const unsigned char *stop, double max_seconds, unsigned threads) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (dev == nil) return 1;
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:kSource options:nil error:&err];
        if (lib == nil) return 2;
        id<MTLFunction> fn = [lib newFunctionWithName:@"spin"];
        if (fn == nil) return 2;
        id<MTLComputePipelineState> pso = [dev newComputePipelineStateWithFunction:fn error:&err];
        id<MTLBuffer> out = [dev newBufferWithLength:(NSUInteger)threads * sizeof(float)
                                             options:MTLResourceStorageModePrivate];
        id<MTLCommandQueue> queue = [dev newCommandQueue];
        if (pso == nil || out == nil || queue == nil) return 3;
        NSUInteger tg = pso.maxTotalThreadsPerThreadgroup;
        NSDate *end = [NSDate dateWithTimeIntervalSinceNow:max_seconds];
        while (!__atomic_load_n(stop, __ATOMIC_RELAXED) && [end timeIntervalSinceNow] > 0) {
            id<MTLCommandBuffer> cb = [queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = cb ? [cb computeCommandEncoder] : nil;
            if (cb == nil || enc == nil) return 5;
            [enc setComputePipelineState:pso];
            [enc setBuffer:out offset:0 atIndex:0];
            [enc dispatchThreads:MTLSizeMake(threads, 1, 1)
                threadsPerThreadgroup:MTLSizeMake(tg, 1, 1)];
            [enc endEncoding];
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            [cb addCompletedHandler:^(id<MTLCommandBuffer> done) {
                dispatch_semaphore_signal(sem);
            }];
            [cb commit];
            if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) return 7;
            if (cb.status == MTLCommandBufferStatusError) return 6;
        }
        return 0;
    }
}

int diescope_probe_load(const unsigned char *stop, double max_seconds, unsigned threads) {
    @try {
        return run(stop, max_seconds, threads);
    } @catch (NSException *e) {
        return 4;
    }
}
