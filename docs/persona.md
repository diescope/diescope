# Who Diescope is for

What Diescope does is in the [README](../README.md). What follows about its readers is
assumed; the last section lists what to check.

## Sam, who owns the box

Sam is an ML or ML-infra engineer who trains or serves models on NVIDIA GPUs they control:
a workstation, a lab server, a consumer RTX card running local models, or a rented
bare-metal or whole-GPU machine. Sam has root on it, or can ask the one person who does.

**The trigger.** `nvidia-smi` says the GPU is 95% busy, and the job is still slower than
expected. Sam may already have a live second number: DCGM's profiling metrics, Utilyze,
or the MFU a training script logs. None of them keeps one command's run to compare
later and show someone.

**The need.** A record of one command's chip use that Sam can compare before and after a
change, and show.

**What Sam does.** Steps 1 to 3 work today; step 4 is planned.

1. `diescope run --report <folder> -- <the command Sam already runs>`, and reads
   GPU-Util, DIE-Util, the gap and the limiting unit.
2. Changes one thing (batch size, precision, kernel, model) and runs it again.
3. `diescope view` puts the runs on one page, one under another, and Sam sends the page
   to a teammate.
4. Publishes a run that surprised them, under their GitHub name, and links it.

**What Sam needs from Diescope.**

- One command around the program Sam already runs, with nothing to change in it.
- Every number with how it was measured, and the run's notes beside it.
- A limiting unit that points at what to change next, or says that no unit is near its
  peak.
- Runs that compare: the same work before and after, in runs long enough that start-up
  doesn't swamp them.

**What stops Sam.**

- Counter access. The driver allows only administrators by default. A container needs
  `CAP_SYS_ADMIN` or the host's module option, and most container rentals (RunPod pods,
  Vast containers, Salad, CoreWeave Kubernetes) grant neither.
- Drivers. CUPTI 13.3 needs a newer driver than many cloud images ship; driver 570 with
  CUDA 12 is common.
- Another reader of the counters: Nsight Compute, or Nsight Systems' GPU metrics. The
  README counts DCGM profiling too, but Diescope beside DCGM is untested.
- Install. Diescope is a Rust tool, installed with `cargo install` and Rust 1.88, and
  Sam may have no Rust toolchain.
- Hardware. NVIDIA on Linux x86-64, Turing to Blackwell's GB20x chips: not B200, not
  GH200. MIG instances and vGPUs are untried.

## The reader on diescope.com

Usually Sam before installing. They arrive from a link someone posted, or from a search
for a GPU and a workload, and see each run's profile: its numbers, limiting unit and
notes, never a ranking. The site's job is to get them to run Diescope on their own command.

They need to trust a published run: who submitted it, and that its whole report folder is
there to check.

## The person Sam sends a page to

They don't have Diescope. They open one HTML file and need it to stand on its own: what
ran, on which GPU, what each number means.

## Later readers

- **People comparing GPUs for a workload,** once workloads pin their work, so two runs of
  one workload did the same thing.
- **Fleet operators,** once Diescope can feed their monitoring.
- **Contributors** who add chips, counters or workloads.
- **Researchers** checking the method, served by its disclosure rather than addressed.
- **Apple and AMD users,** once Diescope measures their chips.

## Not for

- **Kernel developers tuning one kernel.** Nsight Compute shows per-kernel detail
  Diescope does not.
- **Hardware buyers wanting a benchmark.** DIE-Util is how busy one workload kept a chip,
  not how fast the chip is.
- **Anyone without counter access:** managed notebooks, and containers whose host keeps
  the counters closed.

## Assumptions to check

- Sam has root, or can get the driver option set.
- Diescope runs beside DCGM profiling, or Sam's GPUs aren't under it.
- Sam's existing tools don't already keep a per-run record of chip use.
- Readers who arrive from a posted link go on to install.
