use super::*;

#[test]
fn a_thermal_slowdown_stops_a_load() {
    let hot = Some(ThrottleReasons::HW_THERMAL_SLOWDOWN);
    assert_eq!(
        stop_reason(hot, Some(40), Some(90)).as_deref(),
        Some("the GPU slowed its clocks for heat")
    );
}

#[test]
fn a_power_cap_alone_does_not_stop_a_load() {
    let capped = Some(ThrottleReasons::SW_POWER_CAP);
    assert_eq!(stop_reason(capped, Some(70), Some(90)), None);
}

#[test]
fn a_load_stops_within_5_degrees_of_the_slowdown_point() {
    assert!(stop_reason(None, Some(85), Some(90)).is_some());
    assert!(stop_reason(None, Some(84), Some(90)).is_none());
    assert!(stop_reason(None, Some(95), None).is_none());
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
    let why = cool_down(|| temps.next(), 90, || pauses += 1);
    assert_eq!((why, pauses), (None, 3));
}

#[test]
fn a_gpu_that_stays_hot_for_the_whole_wait_is_refused_with_the_reason() {
    let mut pauses = 0;
    let why = cool_down(|| Some(83), 90, || pauses += 1);
    assert_eq!(
        why.as_deref(),
        Some("GPU at 83 °C after 60 s; needed 80 °C or less")
    );
    assert_eq!(pauses, 60);
}
