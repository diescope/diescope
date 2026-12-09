use super::*;

/// A scripted interval of `residency` ticks: OFF, then the powered states.
fn interval(residency: &[u64]) -> Interval {
    Interval {
        dt_ns: 100_000_000,
        taken_after_ns: 0,
        residency: residency.to_vec(),
    }
}

fn util(residency: &[u64]) -> Option<f64> {
    decode(&interval(residency)).map(|r| r.util_pct)
}

/// GPU-Util is the ticks outside OFF over all ticks: 0 of 2.4 M idle, all of them full,
/// and 720 000 of 2.4 M, a duty of 30%.
#[test]
fn idle_load_and_duty_read_true() {
    assert_eq!(util(&[2_400_000, 0, 0]), Some(0.0));
    assert_eq!(util(&[0, 1_200_000, 1_200_000]), Some(100.0));
    assert_eq!(util(&[1_680_000, 720_000, 0]), Some(30.0));
}

/// A tick in any powered state counts, the OFF state is the only one that doesn't: 600 000
/// in P1 and 600 000 in the last of eight states are half of 2.4 M.
#[test]
fn every_powered_state_counts_for_util() {
    let r = [1_200_000, 600_000, 0, 0, 0, 0, 0, 0, 600_000];
    assert_eq!(util(&r), Some(50.0));
}

#[test]
fn an_empty_interval_is_none() {
    assert_eq!(util(&[0; 16]), None);
    assert_eq!(util(&[]), None);
}

#[test]
fn a_second_gpuph_adds_or_fails() {
    let mut total = Vec::new();
    add_residency(&mut total, &[10, 0, 5]).unwrap();
    add_residency(&mut total, &[2, 3, 0]).unwrap();
    assert_eq!(total, [12, 3, 5]);
    assert!(add_residency(&mut total, &[1, 1]).is_err());
    assert_eq!(total, [12, 3, 5]);
}

#[test]
fn gpuph_vanishing_after_open_is_an_error() {
    let with = interval(&[5, 5]);
    let without = interval(&[]);
    assert_eq!(checked(with.clone()), Ok(with));
    assert!(checked(without).unwrap_err().contains("GPU Stats / GPUPH"));
    assert!(checked(interval(&[7])).is_err());
}

fn table(pairs: &[(u32, u32)]) -> Vec<u8> {
    pairs
        .iter()
        .flat_map(|&(f, mv)| [f.to_le_bytes(), mv.to_le_bytes()].concat())
        .collect()
}

#[test]
fn tables_decode_in_hz_or_khz() {
    let m1_ultra = [0, 389, 486, 648, 778, 972, 1296];
    let hz: Vec<(u32, u32)> = m1_ultra.iter().map(|&m| (m * 1_000_000, 900)).collect();
    assert_eq!(
        freq_table_mhz(&table(&[
            (0, 400),
            (388_800_000, 631),
            (1_296_000_000, 912)
        ])),
        Some(vec![0, 388, 1296])
    );
    assert_eq!(freq_table_mhz(&table(&hz)), Some(m1_ultra.to_vec()));
    assert_eq!(
        freq_table_mhz(&table(&[(0, 125), (338_000, 610), (1_578_000, 1040)])),
        Some(vec![0, 338, 1578])
    );
}

#[test]
fn other_tables_are_refused() {
    let t = table(&[(109_226, 556), (67_423, 615), (49_201, 675), (31_751, 875)]);
    assert_eq!(freq_table_mhz(&t), None);
    assert_eq!(freq_table_mhz(&table(&[(0, 0), (0, 0)])), None);
    assert_eq!(freq_table_mhz(&table(&[(1_000_000_000, 900)])), None);
    assert_eq!(freq_table_mhz(&[]), None);
}

/// A state past the table counts toward `powered` but is left out of the clock.
#[test]
fn a_span_clocks_the_states_the_table_covers() {
    let s = span(&interval(&[1_000, 600, 300, 100]), &[0, 400, 1000], 0, 100);
    assert_eq!(s.covered, 900);
    assert_eq!(s.powered, 1_000);
    assert_eq!(s.mhz_ticks, 400.0 * 600.0 + 1000.0 * 300.0);
}

#[test]
fn a_span_shares_by_the_time_inside_a_window() {
    let s = span(&interval(&[0, 1]), &[0, 400], 100, 200);
    assert_eq!(s.share(150, 1_000), 0.5);
    assert_eq!(s.share(0, 1_000), 1.0);
    assert_eq!(s.share(300, 400), 0.0);
}
