use super::*;

pub(super) fn blocks_span(smid: u64, from: u64, to: u64, ns: u64) -> Stamp {
    Stamp {
        cycles: ns,
        ns,
        smid,
        first_start_ns: Some(from),
        last_end_ns: Some(to),
    }
}

pub(super) fn recorded(json: &str) -> Timing {
    serde_json::from_str(json).unwrap()
}

pub(super) fn recorded_a100_load() -> Timing {
    recorded(include_str!("../testdata/a100_tensor_load0_timing.json"))
}

#[test]
fn loads_are_all_sms_then_half_a_quarter_and_one() {
    assert_eq!(block_counts(72), [72, 36, 18, 1]);
    assert_eq!(block_counts(4), [4, 2, 1]);
    assert_eq!(block_counts(1), [1]);
}
