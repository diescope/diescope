import ctypes
lib = ctypes.CDLL('/opt/rocm/lib/libamd_smi.so')
print('amdsmi_init status', lib.amdsmi_init(ctypes.c_uint64(1 << 1)))
n = ctypes.c_uint32(0)
lib.amdsmi_get_socket_handles(ctypes.byref(n), None)
socks = (ctypes.c_void_p * n.value)()
lib.amdsmi_get_socket_handles(ctypes.byref(n), socks)
print('gpu_index type metric status value')
idx = 0
for s in socks:
    pn = ctypes.c_uint32(0)
    lib.amdsmi_get_processor_handles(ctypes.c_void_p(s), ctypes.byref(pn), None)
    procs = (ctypes.c_void_p * pn.value)()
    lib.amdsmi_get_processor_handles(ctypes.c_void_p(s), ctypes.byref(pn), procs)
    for p in procs:
        for t in range(5):
            for m in range(15):
                v = ctypes.c_int64(0)
                rc = lib.amdsmi_get_temp_metric(ctypes.c_void_p(p), ctypes.c_uint32(t), ctypes.c_uint32(m), ctypes.byref(v))
                print(f'{idx} {t} {m} {rc} {v.value}')
        idx += 1
lib.amdsmi_shut_down()
