# Recorded amd-smi temperature output

`amdsmi-temp-lucienne.txt` is the output of `amd-smi version`, `amd-smi list`,
`amd-smi metric --temperature --json`, `amd-smi static --limit --json` and
`amd-smi metric --temperature`, run once on 2026-12-05 on a Ryzen 5 5500U laptop
(Lucienne iGPU, gfx90c, PCI 0000:04:00.0), amd-smi 27.2.0, ROCm 10.2.0. It shows a GPU
that reports an edge temperature (38 C) and no hotspot temperature or slowdown and
shutdown limits ("N/A"). The command line tool is a layer above `amdsmi_get_temp_metric`,
so the capture says which readings the library has for this GPU, not the status code it
answers a missing one with. No MI300X capture exists yet.
