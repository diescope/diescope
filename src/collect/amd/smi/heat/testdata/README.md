# Recorded amd-smi temperature output

`amdsmi-temp-lucienne.txt` is the output of `amd-smi version`, `amd-smi list`,
`amd-smi metric --temperature --json`, `amd-smi static --limit --json` and
`amd-smi metric --temperature`, run once on 2026-12-05 on a Ryzen 5 5500U laptop
(Lucienne iGPU, gfx90c, PCI 0000:04:00.0), amd-smi 27.2.0, ROCm 10.2.0. It shows a GPU
that reports an edge temperature (38 C) and no hotspot temperature or slowdown and
shutdown limits ("N/A"). The command line tool is a layer above `amdsmi_get_temp_metric`,
so the capture says which readings the library has for this GPU, not the status code it
answers a missing one with.

`amdsmi-temp-mi300x.txt` is the output of `amdsmi-temp-probe.py`, run as
`sudo python3 -I amdsmi-temp-probe.py > amdsmi-temp-mi300x.txt` on a 2-GPU MI300X VM
(amd-smi 26.2.2, ROCm 7.2.4) on 2026-12-05. Source: results session
2026-12-05-amd-mi300x-0-5-2, box/heat-evidence/heat-probe.stdout (captured with
`amdsmi-temp-probe.py` on GPU 0 and 1 of the MI300X VM). The program loads
/opt/rocm/lib/libamd_smi.so with ctypes, initializes AMD GPUs only, and calls
`amdsmi_get_temp_metric` for every GPU, sensor type 0 to 4 and metric 0 to 14.
Columns: GPU index, sensor type, metric, status, value. For the hotspot sensor (type 1)
CURRENT reads 43 and the critical, critical hysteresis and emergency metrics (5, 6, 7)
answer status 0 with value 0; the other limit metrics answer status 2. `amd-smi metric
--json` there shows the same hotspot temperature and `amd-smi static --json` has no limit
field.

The table limit for gfx942 is 100 C, the hotspot slowdown value of AMD SMI's `static --limit`
sample (SLOWDOWN_HOTSPOT_TEMPERATURE 100, SHUTDOWN_HOTSPOT_TEMPERATURE 110;
instinct.docs.amd.com, amd-smi-virt, how_to/amdsmi_cli_usage). A guest of an SR-IOV
GPU gets no range from the driver (smu_v13_0_6_ppt.c, smu_v13_0_6_get_thermal_temperature_range,
Linux 6.12), which is why the library reads 0 there.
