use super::*;
use crate::calibrate::judge::Verdict;

fn workload(unit: &str) -> &'static Workload {
    WORKLOADS.iter().find(|w| w.unit == unit).unwrap()
}

#[test]
fn the_new_units_are_measured_on_12_0_8_6_9_0_and_8_9() {
    for unit in ["Int/logic", "Load/store", "Tensor", "L2"] {
        assert!(not_measured(workload(unit), (12, 0), "Blackwell").is_none());
        assert!(not_measured(workload(unit), (8, 6), "Ampere").is_none());
        assert!(not_measured(workload(unit), (9, 0), "Hopper").is_none());
        assert!(not_measured(workload(unit), (8, 9), "Ada").is_none());
    }
}

#[test]
fn elsewhere_they_read_as_not_calibrated_naming_the_architecture() {
    for unit in ["Int/logic", "Load/store", "Tensor", "L2"] {
        for (major, minor, arch) in [(7, 5, "Turing"), (12, 1, "Blackwell")] {
            let j = not_measured(workload(unit), (major, minor), arch).unwrap();
            let why =
                format!("no measured workload for {arch} (compute capability {major}.{minor})");
            assert_eq!(j.verdict, Verdict::NotCalibrated);
            assert_eq!(j.reasons, std::slice::from_ref(&why));
            assert_eq!(j.checks, [why]);
        }
    }
}

#[test]
fn fp32_and_dram_are_measured_everywhere_calibrate_runs() {
    for unit in ["FP32", "DRAM"] {
        for major in [8, 9, 10, 12] {
            assert!(not_measured(workload(unit), (major, 0), "x").is_none());
        }
    }
}
