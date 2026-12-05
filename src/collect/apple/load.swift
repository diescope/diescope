import Foundation
import Metal
import QuartzCore

let launchEpoch = Date().timeIntervalSince1970

let src = """
#include <metal_stdlib>
using namespace metal;
constant uint ITERS = 4096;
kernel void fma_loop(device float *out [[buffer(0)]], uint id [[thread_position_in_grid]]) {
    float a0 = id, a1 = id + 1, a2 = id + 2, a3 = id + 3, a4 = id + 4, a5 = id + 5, a6 = id + 6, a7 = id + 7;
    float b0 = id+8, b1=id+9, b2=id+10, b3=id+11, b4=id+12, b5=id+13, b6=id+14, b7=id+15;
    const float m = 0.9999f, c = 0.0001f;
    for (uint i = 0; i < ITERS; i++) {
        a0 = fma(a0, m, c); a1 = fma(a1, m, c); a2 = fma(a2, m, c); a3 = fma(a3, m, c);
        a4 = fma(a4, m, c); a5 = fma(a5, m, c); a6 = fma(a6, m, c); a7 = fma(a7, m, c);
        b0 = fma(b0, m, c); b1 = fma(b1, m, c); b2 = fma(b2, m, c); b3 = fma(b3, m, c); b4 = fma(b4, m, c); b5 = fma(b5, m, c); b6 = fma(b6, m, c); b7 = fma(b7, m, c);
    }
    out[id] = a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7 + b0+b1+b2+b3+b4+b5+b6+b7;
}
kernel void copy(device const float4 *src [[buffer(0)]], device float4 *dst [[buffer(1)]],
                 uint id [[thread_position_in_grid]]) {
    dst[id] = src[id];
}
"""
let iters = 4096.0

let args = CommandLine.arguments
let mode = args.count > 1 ? args[1] : "fma"
let seconds = args.count > 2 ? Double(args[2])! : 5
let duty = args.count > 3 && mode != "step" ? Double(args[3])! : 1
let stepIdle = args.count > 3 && mode == "step" ? Double(args[3])! : 0

let chains = 16.0

let dev = MTLCreateSystemDefaultDevice()!
let lib = try! dev.makeLibrary(source: src, options: nil)
let q = dev.makeCommandQueue()!
let fma = ["fma", "step"].contains(mode)
guard let kernel = ["fma": "fma_loop", "step": "fma_loop", "copy": "copy"][mode] else {
    print("usage: load fma|copy|step SECONDS [DUTY|IDLE_S] [copy: SIZE_MIB, 1024 by default]")
    exit(2)
}
let pso = try! dev.makeComputePipelineState(function: lib.makeFunction(name: kernel)!)

let threads: Int
var bufs: [MTLBuffer] = []
if fma {
    threads = 40 * 1024 * 16
    bufs = [dev.makeBuffer(length: threads * 4, options: .storageModePrivate)!]
} else {
    let copyMiB = args.count > 4 ? Int(args[4]) ?? 0 : 1024
    if copyMiB < 1 {
        print("copy's SIZE_MIB must be a whole number of at least 1")
        exit(2)
    }
    let bytes = copyMiB << 20
    threads = bytes / 16
    bufs = [dev.makeBuffer(length: bytes, options: .storageModePrivate)!,
            dev.makeBuffer(length: bytes, options: .storageModePrivate)!]
}
let tgWidth = pso.maxTotalThreadsPerThreadgroup
let tg = MTLSize(width: tgWidth, height: 1, depth: 1)

func dispatch() -> MTLCommandBuffer {
    let cb = q.makeCommandBuffer()!
    let e = cb.makeComputeCommandEncoder()!
    e.setComputePipelineState(pso)
    for (i, b) in bufs.enumerated() { e.setBuffer(b, offset: 0, index: i) }
    e.dispatchThreads(MTLSize(width: threads, height: 1, depth: 1), threadsPerThreadgroup: tg)
    e.endEncoding()
    cb.commit()
    return cb
}

dispatch().waitUntilCompleted()
var n = 0
var gpuTime = 0.0
let start = Date()
var inflight: [MTLCommandBuffer] = []
let perSecond = ProcessInfo.processInfo.environment["LOAD_PER_SECOND"] == "1"
var doneBySecond: [Int: Int] = [:]
let dispatchLog = ProcessInfo.processInfo.environment["LOAD_DISPATCH_LOG"] == "1"
let hostToEpoch = Date().timeIntervalSince1970 - CACurrentMediaTime()
var spans: [(Double, Double)] = []
var stepEpoch: Double? = nil
func finished(_ cb: MTLCommandBuffer) {
    if mode == "step" && stepEpoch == nil { stepEpoch = cb.gpuStartTime + hostToEpoch }
    gpuTime += cb.gpuEndTime - cb.gpuStartTime
    doneBySecond[Int(Date().timeIntervalSince(start)), default: 0] += 1
    if dispatchLog { spans.append((cb.gpuStartTime + hostToEpoch, cb.gpuEndTime + hostToEpoch)) }
}
if stepIdle > 0 { usleep(useconds_t(stepIdle * 1e6)) }
while Date().timeIntervalSince(start) < seconds {
    if duty < 1 {
        let cb = dispatch()
        cb.waitUntilCompleted()
        n += 1
        let busy = cb.gpuEndTime - cb.gpuStartTime
        finished(cb)
        usleep(useconds_t(busy * (1 - duty) / duty * 1e6))
        continue
    }
    inflight.append(dispatch())
    n += 1
    if inflight.count >= 3 {
        let cb = inflight.removeFirst()
        cb.waitUntilCompleted()
        finished(cb)
    }
}
for cb in inflight { cb.waitUntilCompleted(); finished(cb) }
let wall = Date().timeIntervalSince(start)
if perSecond {
    print(String(format: "start_epoch=%.3f", start.timeIntervalSince1970))
    let per = fma ? Double(threads) * iters * (chains * 2) / 1e12 : Double(threads) * 32 / 1e9
    for s in doneBySecond.keys.sorted() {
        print(String(format: "second=%d %@=%.3f", s, fma ? "tflops" : "gbps",
                     Double(doneBySecond[s]!) * per))
    }
}
if let e = stepEpoch { print(String(format: "step_epoch=%.6f", e)) }
if dispatchLog {
    print(String(format: "launch_epoch=%.6f", launchEpoch))
    if fma {
        print(String(format: "dispatch_flops=%.6e", Double(threads) * iters * (chains * 2)))
    }
    for (a, b) in spans { print(String(format: "dispatch=%.6f %.6f", a, b)) }
}
if fma {
    let flops = Double(threads) * iters * (chains * 2) * Double(n)
    print(String(format: "mode=\(mode) dispatches=%d wall_s=%.3f gpu_s=%.3f tflops_wall=%.3f tflops_gpu=%.3f",
                 n, wall, gpuTime, flops / wall / 1e12, flops / gpuTime / 1e12))
} else {
    let bytes = Double(threads) * 16 * 2 * Double(n)
    print(String(format: "mode=copy dispatches=%d wall_s=%.3f gpu_s=%.3f gbps_wall=%.1f gbps_gpu=%.1f",
                 n, wall, gpuTime, bytes / wall / 1e9, bytes / gpuTime / 1e9))
}
