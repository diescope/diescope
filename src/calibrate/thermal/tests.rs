use super::*;

#[test]
fn a_load_stops_within_5_degrees_of_the_slowdown_point() {
    let near = |t, s| near_limit(t, s, "slowdown point");
    assert!(near(Some(85), Some(90)).is_some());
    assert!(near(Some(84), Some(90)).is_none());
    assert!(near(Some(95), None).is_none());
}

#[test]
fn a_load_starts_10_degrees_under_the_slowdown_point_or_unread() {
    assert!(cool_enough(Some(80), 90));
    assert!(!cool_enough(Some(81), 90));
    assert!(cool_enough(None, 90));
}

#[test]
fn a_gpu_still_over_the_start_margin_after_the_wait_does_not_start() {
    assert_eq!(
        still_hot(Some(83), 90).as_deref(),
        Some("GPU at 83 °C after 60 s; needed 80 °C or less")
    );
    assert_eq!(still_hot(Some(80), 90), None);
    assert_eq!(still_hot(None, 90), None);
}

#[test]
fn a_gpu_that_cools_within_the_wait_starts_the_load() {
    let mut temps = [88, 84, 81, 79].into_iter();
    let mut pauses = 0;
    let why = cool_down(|| Ok(temps.next()), 90, || pauses += 1).unwrap();
    assert_eq!((why, pauses), (None, 3));
}

#[test]
fn a_gpu_that_stays_hot_for_the_whole_wait_is_refused_with_the_reason() {
    let mut pauses = 0;
    let why = cool_down(|| Ok(Some(83)), 90, || pauses += 1).unwrap();
    assert_eq!(
        why.as_deref(),
        Some("GPU at 83 °C after 60 s; needed 80 °C or less")
    );
    assert_eq!(pauses, 60);
}

#[test]
fn a_reading_that_fails_during_the_wait_ends_it_with_the_error() {
    let mut pauses = 0;
    let mut reads = 0;
    let why = cool_down(
        || {
            reads += 1;
            if reads == 3 {
                anyhow::bail!("amd-smi: injected")
            }
            Ok(Some(88))
        },
        90,
        || pauses += 1,
    );
    assert_eq!(why.unwrap_err().to_string(), "amd-smi: injected");
    assert_eq!(pauses, 2);
}
