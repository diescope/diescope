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
