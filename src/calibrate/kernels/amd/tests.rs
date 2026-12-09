use super::loader::{self, check, device_target, load_object, object_target, Runtime};
use super::*;
use anyhow::{anyhow, Result};
use std::cell::Cell;
use std::rc::Rc;

const HIP_7_2: i32 = 7 * 10_000_000 + 2 * 100_000 + 26;
const HIP_6_0: i32 = 6 * 10_000_000;

fn elf(machine: u16, flags: u32) -> Vec<u8> {
    let mut h = vec![0u8; 64];
    h[..4].copy_from_slice(b"\x7fELF");
    h[18..20].copy_from_slice(&machine.to_le_bytes());
    h[48..52].copy_from_slice(&flags.to_le_bytes());
    h
}

#[test]
fn the_embedded_object_is_built_for_gfx942() {
    assert_eq!(object_target(OBJECT).unwrap(), "gfx942");
}

#[test]
fn an_object_that_is_not_amdgpu_has_no_target() {
    assert!(
        object_target(b"not an elf file at all, but long enough to read a header from").is_err()
    );
    assert!(object_target(&elf(62, 0x4c)).is_err());
    assert!(object_target(&elf(224, 0x36)).unwrap().contains("0x36"));
}

#[test]
fn the_device_target_is_the_arch_name_without_its_features() {
    let mut props = b"AMD Instinct MI300X\0".to_vec();
    props.extend_from_slice(&[0, 0, 7, 0]);
    props.extend_from_slice(b"gfx942:sramecc+:xnack-\0\0");
    assert_eq!(device_target(&props).as_deref(), Some("gfx942"));
    assert_eq!(device_target(b"AMD Radeon Graphics\0\0"), None);
}

#[test]
fn a_device_of_another_target_is_refused_naming_both_and_the_runtime() {
    let why = check(HIP_7_2, "gfx90c", OBJECT).unwrap_err().to_string();
    assert_eq!(why, "code object target gfx942, device gfx90c (HIP 7.2.26)");
}

#[test]
fn a_runtime_below_the_minimum_is_refused_naming_it() {
    let why = check(HIP_6_0, "gfx942", OBJECT).unwrap_err().to_string();
    assert_eq!(
        why,
        "the HIP runtime is HIP 6.0.0; the code object needs HIP 7 or later \
         (code object target gfx942, device gfx942)"
    );
}

#[test]
fn an_old_runtime_on_another_target_names_both_targets() {
    let why = check(HIP_6_0, "gfx90c", OBJECT).unwrap_err().to_string();
    assert!(
        why.ends_with("(code object target gfx942, device gfx90c)"),
        "{why}"
    );
}

#[test]
fn a_matching_runtime_and_device_take_the_object() {
    check(HIP_7_2, "gfx942", OBJECT).unwrap();
}

struct Fake {
    id: u32,
    version: Result<i32, &'static str>,
    target: Result<&'static str, &'static str>,
    select: Result<(), &'static str>,
    load: Result<(), &'static str>,
    current: Rc<Cell<u32>>,
    loaded_on: Cell<Option<u32>>,
}

impl Fake {
    fn on(id: u32, current: &Rc<Cell<u32>>) -> Fake {
        Fake {
            id,
            version: Ok(HIP_7_2),
            target: Ok("gfx942"),
            select: Ok(()),
            load: Ok(()),
            current: Rc::clone(current),
            loaded_on: Cell::new(None),
        }
    }

    fn alone() -> Fake {
        Fake::on(0, &Rc::new(Cell::new(0)))
    }
}

impl Runtime for Fake {
    type Module = ();
    fn version(&self) -> Result<i32> {
        self.version.map_err(|e| anyhow!(e))
    }
    fn target(&self) -> Result<String> {
        self.target.map(str::to_string).map_err(|e| anyhow!(e))
    }
    fn select(&self) -> Result<()> {
        self.select.map_err(|e| anyhow!(e))?;
        self.current.set(self.id);
        Ok(())
    }
    fn load(&self) -> Result<()> {
        self.loaded_on.set(Some(self.current.get()));
        self.load.map_err(|e| anyhow!(e))
    }
}

#[test]
fn a_refused_object_is_never_handed_to_the_runtime() {
    let rt = Fake {
        target: Ok("gfx90c"),
        ..Fake::alone()
    };
    assert!(load_object(&rt).is_err());
    assert_eq!(rt.loaded_on.get(), None);
    load_object(&Fake::alone()).unwrap();
}

#[test]
fn a_failed_version_read_stops_before_the_target_and_the_load() {
    let rt = Fake {
        version: Err("version read failed"),
        ..Fake::alone()
    };
    let why = load_object(&rt).unwrap_err().to_string();
    assert_eq!(why, "version read failed");
    assert_eq!(rt.loaded_on.get(), None);
}

#[test]
fn a_failed_target_read_stops_before_the_load() {
    let rt = Fake {
        target: Err("no gfx target"),
        ..Fake::alone()
    };
    assert_eq!(load_object(&rt).unwrap_err().to_string(), "no gfx target");
    assert_eq!(rt.loaded_on.get(), None);
}

#[test]
fn a_failed_select_stops_before_the_load() {
    let rt = Fake {
        select: Err("hipSetDevice: invalid device (HIP error 101)"),
        ..Fake::alone()
    };
    let why = load_object(&rt).unwrap_err().to_string();
    assert_eq!(why, "hipSetDevice: invalid device (HIP error 101)");
    assert_eq!(rt.loaded_on.get(), None);
}

#[test]
fn a_failed_load_names_hipmoduleloaddata_and_the_runtimes_text() {
    let rt = Fake {
        load: Err("hipModuleLoadData: invalid image (HIP error 200)"),
        ..Fake::alone()
    };
    let why = format!("{:#}", load_object(&rt).unwrap_err());
    assert_eq!(
        why,
        "hipModuleLoadData: hipModuleLoadData: invalid image (HIP error 200)"
    );
    assert_eq!(rt.loaded_on.get(), Some(0));
}

#[test]
fn a_load_goes_to_the_device_it_was_checked_on_when_another_was_opened_after() {
    let current = Rc::new(Cell::new(0));
    let a = Fake::on(1, &current);
    let b = Fake::on(2, &current);
    b.select().unwrap();
    load_object(&a).unwrap();
    assert_eq!(a.loaded_on.get(), Some(1));
    load_object(&b).unwrap();
    assert_eq!(b.loaded_on.get(), Some(2));
}

#[test]
fn the_constants_match_the_kernel_sources() {
    let hip = |name: &str, want: &str| {
        let src = match name {
            "vector" => include_str!("vector.hip"),
            "matrix" => include_str!("matrix.hip"),
            "lds" => include_str!("lds.hip"),
            "l2" => include_str!("l2.hip"),
            _ => include_str!("stamp.hip"),
        };
        assert!(src.contains(want), "{name}.hip lacks {want}");
    };
    hip("stamp", "constexpr int THREADS = 1024;");
    hip("vector", "constexpr int CHAINS = 8;");
    hip("vector", "constexpr int UNROLL = 32;");
    hip("matrix", "constexpr int MFMA_CHAINS = 4;");
    hip("matrix", "constexpr int MFMA_UNROLL = 8;");
    hip("lds", "constexpr int LDS_UNROLL = 8;");
    hip("l2", "constexpr int L2_UNROLL = 8;");
}

fn work(unit: &str, blocks: u32, vecs: u64) -> f64 {
    let w = AMD_WORKLOADS.iter().find(|w| w.unit == unit).unwrap();
    w.work(blocks, vecs, 1).unwrap()
}

#[test]
fn the_kernel_arguments_have_the_widths_of_its_signature() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<Args>(), 40);
    assert_eq!(offset_of!(Args, vecs), 24);
    assert_eq!(offset_of!(Args, iters), 28);
    assert_eq!(offset_of!(Args, stamps), 32);
}

#[test]
fn a_count_the_kernels_arguments_cannot_hold_is_refused() {
    let hbm = AMD_WORKLOADS.iter().find(|w| w.unit == "HBM").unwrap();
    assert!(hbm.work(1, u64::from(u32::MAX), 1).is_ok());
    let why = hbm.work(1, 1 << 32, 1).unwrap_err().to_string();
    assert_eq!(
        why,
        "vecs 4294967296 is more than the kernel's argument holds"
    );
    assert!(hbm.work(1, 1, i32::MAX as u64).is_ok());
    let why = hbm.work(1, 1, 1 << 31).unwrap_err().to_string();
    assert_eq!(
        why,
        "passes 2147483648 is more than the kernel's argument holds"
    );
    assert!(Args::new([0; 3], 1 << 32, 1, 0).is_err());
    assert!(Args::new([0; 3], 1, 1 << 31, 0).is_err());
}

#[test]
fn a_pass_counts_the_work_a_hand_count_gives() {
    assert_eq!(work("Matrix", 1, 0), 8_388_608.0);
    assert_eq!(work("Vector", 1, 0), 524_288.0);
    assert_eq!(work("LDS", 1, 0), 524_288.0);
    assert_eq!(work("L2", 1, 0), 524_288.0);
    assert_eq!(work("Matrix", 304, 0), 304.0 * 8_388_608.0);
    assert_eq!(work("HBM", 304, 1 << 28), (1u64 << 28) as f64 * 32.0);
}

#[test]
fn the_names_stay_inside_the_units_of_the_gfx942_table() {
    let units: Vec<_> = AMD_WORKLOADS.iter().map(|w| w.unit).collect();
    assert_eq!(units, ["Matrix", "Vector", "L2", "LDS", "HBM"]);
}

#[test]
fn the_nvidia_workloads_are_unchanged() {
    use crate::calibrate::kernels::WORKLOADS;
    let rows: Vec<_> = WORKLOADS.iter().map(|w| (w.unit, w.entry)).collect();
    assert_eq!(
        rows,
        [
            ("FP32", "fp32_fma"),
            ("DRAM", "dram_copy"),
            ("Int/logic", "int_alu"),
            ("Load/store", "lsu_copy"),
            ("L1", "l1_copy"),
            ("Tensor", "mma_f16"),
            ("L2", "l2_copy"),
        ]
    );
}

#[test]
#[ignore = "needs an AMD GPU: DIESCOPE_AMD_BUS names its PCI bus ID"]
fn amd_wrong_target_is_refused_on_a_real_runtime() {
    let bus = std::env::var("DIESCOPE_AMD_BUS")
        .expect("set DIESCOPE_AMD_BUS to the PCI bus ID of the AMD GPU");
    let hip = loader::Hip::open(&bus).unwrap();
    let why = load_object(&&hip).err().unwrap().to_string();
    eprintln!("refusal: {why}");
    assert!(
        why.starts_with("code object target gfx942, device gfx90c ("),
        "{why}"
    );
}

#[test]
fn the_cu_count_is_read_from_the_properties_struct_and_refused_when_not_plausible() {
    use super::loader::device_cus;
    let with = |n: i32| {
        let mut props = vec![0u8; 1472];
        props[388..392].copy_from_slice(&n.to_le_bytes());
        props
    };
    assert_eq!(device_cus(&with(304)), Some(304));
    assert_eq!(device_cus(&with(0)), None);
    assert_eq!(device_cus(&with(-1)), None);
    assert_eq!(device_cus(&with(1025)), None);
    assert_eq!(device_cus(&[0u8; 100]), None);
}
