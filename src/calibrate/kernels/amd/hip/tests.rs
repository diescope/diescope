use super::*;
use crate::calibrate::kernels::amd::AMD_WORKLOADS;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// What the devices share: the thread's current device, and how many calls ran on a
/// device other than the one they were made through.
#[derive(Default)]
struct World {
    current: Cell<u32>,
    misplaced: Cell<u32>,
}

struct Fake {
    id: u32,
    world: Rc<World>,
    mem: RefCell<HashMap<u64, Vec<u8>>>,
    next: Cell<u64>,
    launches: RefCell<Vec<(u64, Shape, Args)>>,
    log: RefCell<Vec<String>>,
    calls: RefCell<HashMap<&'static str, usize>>,
    fail: RefCell<HashMap<&'static str, usize>>,
    always: RefCell<Vec<&'static str>>,
    ms: RefCell<HashMap<u64, f32>>,
}

impl Fake {
    fn on(id: u32, world: &Rc<World>) -> Fake {
        Fake {
            id,
            world: Rc::clone(world),
            mem: RefCell::default(),
            next: Cell::new(0),
            launches: RefCell::default(),
            log: RefCell::default(),
            calls: RefCell::default(),
            fail: RefCell::default(),
            always: RefCell::default(),
            ms: RefCell::default(),
        }
    }

    fn new() -> Fake {
        Fake::on(1, &Rc::new(World::default()))
    }

    /// A fake whose `nth` call (counting from 1) of `op` fails.
    fn failing(op: &'static str, nth: usize) -> Fake {
        let f = Fake::new();
        f.fail.borrow_mut().insert(op, nth);
        f
    }

    /// Makes the next call of `op` fail.
    fn fail_next(&self, op: &'static str) {
        let n = self.calls.borrow().get(op).copied().unwrap_or(0);
        self.fail.borrow_mut().insert(op, n + 1);
    }

    fn step(&self, op: &'static str) -> Result<()> {
        if op != "hipSetDevice" && self.world.current.get() != self.id {
            self.world.misplaced.set(self.world.misplaced.get() + 1);
        }
        let n = {
            let mut calls = self.calls.borrow_mut();
            let n = calls.entry(op).or_default();
            *n += 1;
            *n
        };
        if self.always.borrow().contains(&op) || self.fail.borrow().get(op) == Some(&n) {
            bail!("{op}: injected (HIP error 2)");
        }
        Ok(())
    }

    fn id(&self) -> u64 {
        self.next.set(self.next.get() + 0x1000);
        self.next.get()
    }

    fn note(&self, line: String) {
        self.log.borrow_mut().push(line);
    }

    fn count(&self, prefix: &str) -> usize {
        let log = self.log.borrow();
        log.iter().filter(|l| l.starts_with(prefix)).count()
    }
}

impl Gpu for Fake {
    fn device(&self) -> i32 {
        self.id as i32
    }

    fn select(&self) -> Result<()> {
        self.step("hipSetDevice")?;
        self.world.current.set(self.id);
        Ok(())
    }

    fn alloc(&self, bytes: usize) -> Result<u64> {
        self.step("hipMalloc")?;
        let p = self.id();
        self.mem.borrow_mut().insert(p, vec![0xAA; bytes]);
        Ok(p)
    }

    fn free(&self, ptr: u64) -> Result<()> {
        self.note(format!("free {ptr:#x}"));
        self.step("hipFree")?;
        self.mem.borrow_mut().remove(&ptr);
        Ok(())
    }

    fn zero(&self, ptr: u64, _: usize) -> Result<()> {
        self.step("hipMemset")?;
        self.mem.borrow_mut().get_mut(&ptr).unwrap().fill(0);
        Ok(())
    }

    fn read(&self, ptr: u64, out: &mut [u64]) -> Result<()> {
        self.step("hipMemcpy")?;
        let mem = self.mem.borrow();
        let bytes = &mem[&ptr];
        for (i, w) in out.iter_mut().enumerate() {
            *w = u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
        }
        Ok(())
    }

    fn sync(&self) -> Result<()> {
        self.note("sync".into());
        self.step("hipDeviceSynchronize")
    }

    fn load(&self) -> Result<u64> {
        self.step("hipModuleLoadData")?;
        Ok(self.id())
    }

    fn unload(&self, _: u64) -> Result<()> {
        self.note("unload".into());
        self.step("hipModuleUnload")
    }

    fn function(&self, _: u64, name: &str) -> Result<u64> {
        self.step("hipModuleGetFunction")?;
        self.note(format!("function {name}"));
        Ok(self.id())
    }

    fn launch(&self, func: u64, shape: Shape, args: &Args) -> Result<()> {
        self.step("hipModuleLaunchKernel")?;
        self.launches.borrow_mut().push((func, shape, *args));
        let (iters, mut mem) = (args.iters as u64, self.mem.borrow_mut());
        let buf = mem.get_mut(&args.stamps).unwrap();
        for b in 0..u64::from(shape.blocks) {
            let words = [1000 * iters, 100 * iters, b, !1000, 1000 + 100 * iters];
            for (i, w) in words.iter().enumerate() {
                let at = (b as usize * STAMP_WORDS + i) * 8;
                buf[at..at + 8].copy_from_slice(&w.to_le_bytes());
            }
        }
        Ok(())
    }

    fn event(&self) -> Result<u64> {
        self.step("hipEventCreate")?;
        Ok(self.id())
    }

    fn record(&self, event: u64) -> Result<()> {
        self.step("hipEventRecord")?;
        let at = self.launches.borrow().len() as f32 * 20.0;
        self.ms.borrow_mut().insert(event, at);
        Ok(())
    }

    fn finished(&self, event: u64) -> Result<bool> {
        self.step("hipEventQuery")?;
        Ok(self.ms.borrow().contains_key(&event))
    }

    fn wait(&self, _: u64) -> Result<()> {
        self.step("hipEventSynchronize")
    }

    fn elapsed_ms(&self, from: u64, to: u64) -> Result<f32> {
        self.step("hipEventElapsedTime")?;
        let ms = self.ms.borrow();
        Ok(ms[&to] - ms[&from])
    }

    fn drop_event(&self, event: u64) -> Result<()> {
        self.note(format!("drop {event:#x}"));
        self.step("hipEventDestroy")
    }
}

fn workload(unit: &str) -> &'static AmdWorkload {
    AMD_WORKLOADS.iter().find(|w| w.unit == unit).unwrap()
}

struct Set<'g> {
    out: Buffer<'g, Fake>,
    src: Buffer<'g, Fake>,
    dst: Buffer<'g, Fake>,
    stamps: Buffer<'g, Fake>,
}

fn set<'g>(ctx: &Context<'g, Fake>, src: usize, dst: usize, blocks: usize) -> Set<'g> {
    Set {
        out: ctx.alloc(4096).unwrap(),
        src: ctx.alloc(src).unwrap(),
        dst: ctx.alloc(dst).unwrap(),
        stamps: ctx.alloc(blocks * STAMP_BYTES).unwrap(),
    }
}

impl Set<'_> {
    fn bufs(&self) -> Bufs<'_, '_, Fake> {
        Bufs {
            out: &self.out,
            src: &self.src,
            dst: &self.dst,
            stamps: &self.stamps,
        }
    }
}

#[test]
fn a_buffer_is_zeroed_when_made_and_freed_after_a_sync() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let p = {
        let b = ctx.alloc(64).unwrap();
        assert!(gpu.mem.borrow()[&b.ptr].iter().all(|x| *x == 0));
        b.ptr
    };
    let log = gpu.log.borrow();
    let tail = &log[log.len() - 2..];
    assert_eq!(tail, ["sync".to_string(), format!("free {p:#x}")]);
}

#[test]
fn a_compute_workload_launches_one_workgroup_a_cu_with_all_the_lds() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let w = workload("Matrix");
    let f = module.function(w).unwrap();
    let s = set(&ctx, 0, 0, 304);
    f.launch(304, 0, 7, &s.bufs()).unwrap();
    let (_, shape, args) = gpu.launches.borrow()[0];
    let want = Shape {
        blocks: 304,
        threads: 1024,
        shared: 65536,
    };
    assert_eq!(shape, want);
    assert_eq!((args.iters, args.vecs, args.stamps), (7, 0, s.stamps.ptr));
    assert!(gpu
        .log
        .borrow()
        .contains(&"function matrix_mfma".to_string()));
}

#[test]
fn stamps_read_back_in_nanoseconds_from_100_mhz_ticks() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let f = module.function(workload("Vector")).unwrap();
    let s = set(&ctx, 0, 0, 4);
    f.launch(4, 0, 3, &s.bufs()).unwrap();
    let read = s.stamps.read_stamps(4).unwrap();
    assert_eq!(read.len(), 4);
    let two = read[2];
    assert_eq!((two.smid, two.cycles), (2, 3000));
    assert_eq!(two.first_start_ns, Some(10_000));
    assert_eq!(two.last_end_ns, Some(13_000));
    assert_eq!(two.ns, 3_000);
}

#[test]
fn the_stream_copy_takes_one_workgroup_a_cu_and_no_lds() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let w = workload("HBM");
    let f = module.function(w).unwrap();
    let s = set(&ctx, 1600, 1600, 2);
    f.launch(2, 100, 1, &s.bufs()).unwrap();
    let (_, shape, args) = gpu.launches.borrow()[0];
    assert_eq!((shape.blocks, shape.shared), (2, 0));
    assert_eq!((args.vecs, args.src, args.dst), (100, s.src.ptr, s.dst.ptr));
}

#[test]
fn a_buffer_too_small_for_the_kernel_is_refused_naming_it() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let l2 = module.function(workload("L2")).unwrap();
    let s = set(&ctx, 65536, 0, 2);
    let why = l2.launch(2, 0, 1, &s.bufs()).unwrap_err().to_string();
    assert_eq!(why, "L2: the src buffer holds 65536 bytes; 131072 needed");
    let hbm = module.function(workload("HBM")).unwrap();
    let s = set(&ctx, 1600, 1599, 1);
    let why = hbm.launch(1, 100, 1, &s.bufs()).unwrap_err().to_string();
    assert_eq!(why, "HBM: the dst buffer holds 1599 bytes; 1600 needed");
    let s = set(&ctx, 0, 0, 1);
    let why = l2.launch(2, 0, 1, &s.bufs()).unwrap_err().to_string();
    assert_eq!(why, "L2: the stamps buffer holds 40 bytes; 80 needed");
    assert!(gpu.launches.borrow().is_empty());
}

#[test]
fn a_count_wider_than_the_kernels_arguments_is_refused_before_a_launch() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let f = module.function(workload("LDS")).unwrap();
    let s = set(&ctx, 0, 0, 1);
    let why = f.launch(1, 1 << 32, 1, &s.bufs()).unwrap_err().to_string();
    assert_eq!(
        why,
        "vecs 4294967296 is more than the kernel's argument holds"
    );
    let why = f.launch(1, 0, 1 << 31, &s.bufs()).unwrap_err().to_string();
    assert_eq!(
        why,
        "passes 2147483648 is more than the kernel's argument holds"
    );
    f.launch(1, 0, i32::MAX as u64, &s.bufs()).unwrap();
    assert_eq!(gpu.launches.borrow().len(), 1);
}

type Step = fn(&Context<'_, Fake>) -> Result<()>;

fn launch_once(ctx: &Context<'_, Fake>) -> Result<()> {
    let module = ctx.load()?;
    let f = module.function(workload("LDS"))?;
    let s = set(ctx, 0, 0, 1);
    f.launch(1, 0, 1, &s.bufs())
}

#[test]
fn every_runtime_call_that_fails_returns_its_text() {
    let steps: [(&str, Step); 14] = [
        ("hipSetDevice", |c| c.alloc(8).map(|_| ())),
        ("hipMalloc", |c| c.alloc(8).map(|_| ())),
        ("hipMemset", |c| c.alloc(8).map(|_| ())),
        ("hipMemcpy", |c| c.alloc(8)?.read_u64s(&mut [0; 1])),
        ("hipDeviceSynchronize", |c| c.synchronize()),
        ("hipModuleLoadData", |c| c.load().map(|_| ())),
        ("hipModuleGetFunction", |c| {
            c.load()?.function(workload("LDS")).map(|_| ())
        }),
        ("hipModuleLaunchKernel", launch_once),
        ("hipEventCreate", |c| c.timer().map(|_| ())),
        ("hipEventRecord", |c| c.timer()?.start()),
        ("hipEventQuery", |c| c.timer()?.done().map(|_| ())),
        ("hipEventSynchronize", |c| c.timer()?.wait().map(|_| ())),
        ("hipEventElapsedTime", |c| c.timer()?.wait().map(|_| ())),
        ("hipSetDevice", |c| c.timer().map(|_| ())),
    ];
    for (op, step) in steps {
        let gpu = Fake::failing(op, 1);
        let why = step(&Context::new(&gpu)).unwrap_err().to_string();
        assert_eq!(why, format!("{op}: injected (HIP error 2)"), "{op}");
    }
}

#[test]
fn a_buffer_whose_zeroing_failed_is_still_freed() {
    let gpu = Fake::failing("hipMemset", 1);
    assert!(Context::new(&gpu).alloc(8).is_err());
    assert_eq!(gpu.count("free"), 1);
    assert!(gpu.mem.borrow().is_empty());
}

#[test]
fn a_timer_whose_second_event_failed_destroys_the_first() {
    let gpu = Fake::failing("hipEventCreate", 2);
    assert!(Context::new(&gpu).timer().is_err());
    assert_eq!(gpu.count("drop"), 1);
}

#[test]
fn closing_reports_a_failed_sync_free_unload_or_event_destroy() {
    for (op, name) in [("hipDeviceSynchronize", "buffer"), ("hipFree", "buffer")] {
        let gpu = Fake::new();
        let b = Context::new(&gpu).alloc(8).unwrap();
        gpu.fail.borrow_mut().insert(op, 1);
        assert_eq!(
            b.close().unwrap_err().to_string(),
            format!("{op}: injected (HIP error 2)"),
            "{name}"
        );
        assert_eq!(gpu.count("free"), 1);
    }
    let gpu = Fake::new();
    let m = Context::new(&gpu).load().unwrap();
    gpu.fail.borrow_mut().insert("hipModuleUnload", 1);
    assert_eq!(
        m.close().unwrap_err().to_string(),
        "hipModuleUnload: injected (HIP error 2)"
    );
    assert_eq!(gpu.count("unload"), 1);
    let gpu = Fake::new();
    let t = Context::new(&gpu).timer().unwrap();
    gpu.fail.borrow_mut().insert("hipEventDestroy", 1);
    assert_eq!(
        t.close().unwrap_err().to_string(),
        "hipEventDestroy: injected (HIP error 2)"
    );
    assert_eq!(gpu.count("drop"), 2);
}

#[test]
fn a_clean_close_releases_once_and_drop_adds_nothing() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    ctx.alloc(8).unwrap().close().unwrap();
    ctx.load().unwrap().close().unwrap();
    ctx.timer().unwrap().close().unwrap();
    assert_eq!(
        (gpu.count("free"), gpu.count("unload"), gpu.count("drop")),
        (1, 1, 2)
    );
}

#[test]
fn calls_through_one_device_never_run_on_another_opened_after_it() {
    let world = Rc::new(World::default());
    let (a, b) = (Fake::on(1, &world), Fake::on(2, &world));
    let (ctx_a, ctx_b) = (Context::new(&a), Context::new(&b));
    let buf_a = ctx_a.alloc(64).unwrap();
    let buf_b = ctx_b.alloc(64).unwrap();
    let timer_a = ctx_a.timer().unwrap();
    buf_a.zero().unwrap();
    timer_a.start().unwrap();
    let module_b = ctx_b.load().unwrap();
    timer_a.stop().unwrap();
    drop(buf_b);
    drop(module_b);
    buf_a.close().unwrap();
    drop(timer_a);
    assert_eq!(world.misplaced.get(), 0);
}

#[test]
fn drops_do_no_device_work_when_their_device_cannot_be_selected() {
    let world = Rc::new(World::default());
    let (a, b) = (Fake::on(1, &world), Fake::on(2, &world));
    let (ctx_a, ctx_b) = (Context::new(&a), Context::new(&b));
    let buf = ctx_a.alloc(64).unwrap();
    let module = ctx_a.load().unwrap();
    let timer = ctx_a.timer().unwrap();
    let _current = ctx_b.alloc(8).unwrap();
    a.always.borrow_mut().push("hipSetDevice");
    drop((buf, module, timer));
    assert_eq!(world.misplaced.get(), 0);
    for op in ["free", "unload", "drop"] {
        assert_eq!(a.count(op), 0, "{op}");
    }
}

#[test]
fn stamps_for_more_workgroups_than_the_buffer_holds_are_refused_before_reading() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let buf = ctx.alloc(STAMP_BYTES).unwrap();
    let why = buf.read_stamps(u32::MAX).unwrap_err();
    let want = u64::from(u32::MAX) * STAMP_BYTES as u64;
    let have = STAMP_BYTES;
    assert_eq!(
        why.to_string(),
        format!("reading {want} bytes from a {have}-byte buffer")
    );
    assert_eq!(gpu.calls.borrow().get("hipMemcpy"), None);
}

fn bound<'m, 'g>(module: &'m Module<'g, Fake>, w: &'static AmdWorkload) -> Function<'m, 'g, Fake> {
    module.function(w).unwrap()
}

#[test]
fn a_function_borrows_the_module_it_was_looked_up_in() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let f = bound(&module, workload("LDS"));
    let s = set(&ctx, 0, 0, 1);
    f.launch(1, 0, 1, &s.bufs()).unwrap();
    assert_eq!(gpu.launches.borrow().len(), 1);
}

#[test]
fn reading_past_the_buffer_is_refused() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let b = ctx.alloc(16).unwrap();
    let mut out = [0u64; 3];
    assert_eq!(
        b.read_u64s(&mut out).unwrap_err().to_string(),
        "reading 24 bytes from a 16-byte buffer"
    );
}

#[test]
fn a_timer_reports_the_gpu_time_between_its_events() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let module = ctx.load().unwrap();
    let f = module.function(workload("LDS")).unwrap();
    let s = set(&ctx, 0, 0, 1);
    let timer = ctx.timer().unwrap();
    timer.start().unwrap();
    assert!(!timer.done().unwrap());
    f.launch(1, 0, 1, &s.bufs()).unwrap();
    f.launch(1, 0, 1, &s.bufs()).unwrap();
    assert_eq!(timer.stop().unwrap(), 40.0);
    assert!(timer.done().unwrap());
}

#[test]
fn events_and_the_module_are_released_on_drop() {
    let gpu = Fake::new();
    {
        let ctx = Context::new(&gpu);
        let _module = ctx.load().unwrap();
        let _timer = ctx.timer().unwrap();
    }
    assert_eq!((gpu.count("drop"), gpu.count("unload")), (2, 1));
}

#[test]
#[ignore = "needs an AMD GPU: DIESCOPE_AMD_BUS names its PCI bus ID"]
fn a_real_runtime_refuses_another_target_before_allocating() {
    let bus = std::env::var("DIESCOPE_AMD_BUS")
        .expect("set DIESCOPE_AMD_BUS to the PCI bus ID of the AMD GPU");
    let why = HipGpu::open(&bus).err().unwrap().to_string();
    eprintln!("refusal: {why}");
    assert!(
        why.starts_with("code object target gfx942, device gfx90c ("),
        "{why}"
    );
}

#[test]
#[ignore = "needs an MI300X: DIESCOPE_AMD_BUS names its PCI bus ID"]
fn a_real_runtime_allocates_zeroes_reads_and_times() {
    let bus = std::env::var("DIESCOPE_AMD_BUS")
        .expect("set DIESCOPE_AMD_BUS to the PCI bus ID of the AMD GPU");
    let gpu = HipGpu::open(&bus).unwrap();
    let ctx = Context::new(&gpu);
    let buf = ctx.alloc(64).unwrap();
    let timer = ctx.timer().unwrap();
    timer.start().unwrap();
    buf.zero().unwrap();
    let ms = timer.stop().unwrap();
    let mut words = [7u64; 8];
    buf.read_u64s(&mut words).unwrap();
    eprintln!("zeroed 64 bytes in {ms} ms");
    assert_eq!(words, [0; 8]);
    assert!(ms >= 0.0);
    buf.close().unwrap();
    timer.close().unwrap();
}

#[test]
fn a_close_whose_select_fails_reports_it_and_still_cleans_up_on_drop() {
    let gpu = Fake::new();
    let ctx = Context::new(&gpu);
    let b = ctx.alloc(8).unwrap();
    gpu.fail_next("hipSetDevice");
    let why = b.close().unwrap_err().to_string();
    assert_eq!(why, "hipSetDevice: injected (HIP error 2)");
    assert_eq!(gpu.count("free"), 1);
    let m = ctx.load().unwrap();
    gpu.fail_next("hipSetDevice");
    assert!(m.close().is_err());
    assert_eq!(gpu.count("unload"), 1);
    let t = ctx.timer().unwrap();
    gpu.fail_next("hipSetDevice");
    assert!(t.close().is_err());
    assert_eq!(gpu.count("drop"), 2);
}

#[test]
fn a_buffer_from_another_device_is_refused_before_a_launch() {
    let world = Rc::new(World::default());
    let (a, b) = (Fake::on(1, &world), Fake::on(2, &world));
    let (ctx_a, ctx_b) = (Context::new(&a), Context::new(&b));
    let module = ctx_a.load().unwrap();
    let f = module.function(workload("L2")).unwrap();
    let home = set(&ctx_a, 131072, 0, 2);
    let away = set(&ctx_b, 131072, 0, 2);
    let bufs = |out, src, dst, stamps| Bufs {
        out,
        src,
        dst,
        stamps,
    };
    for (name, bad) in [
        ("out", bufs(&away.out, &home.src, &home.dst, &home.stamps)),
        ("src", bufs(&home.out, &away.src, &home.dst, &home.stamps)),
        ("dst", bufs(&home.out, &home.src, &away.dst, &home.stamps)),
        (
            "stamps",
            bufs(&home.out, &home.src, &home.dst, &away.stamps),
        ),
    ] {
        let why = f.launch(2, 0, 1, &bad).unwrap_err().to_string();
        assert_eq!(
            why,
            format!("L2: the {name} buffer is on another device than the module")
        );
    }
    assert!(a.launches.borrow().is_empty() && b.launches.borrow().is_empty());
    f.launch(2, 0, 1, &home.bufs()).unwrap();
}
