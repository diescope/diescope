use super::*;

const MS: fn(u64) -> Duration = Duration::from_millis;

fn read(mask: ThrottleReasons, sm_mhz: u32) -> Reading {
    Reading {
        mask: Some(mask),
        sm_mhz: Some(sm_mhz),
        temp_c: Some(56),
    }
}

fn none() -> ThrottleReasons {
    ThrottleReasons::empty()
}

#[test]
fn one_transient_thermal_read_does_not_stop_a_load() {
    let mut w = Watch::default();
    assert_eq!(w.observe(MS(0), &read(none(), 1967)), None);
    let hot = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 1967);
    assert_eq!(w.observe(MS(20), &hot), None);
    assert_eq!(w.observe(MS(40), &read(none(), 1967)), None);
    assert!(w.notes()[0].contains("1 times"));
}

#[test]
fn a_flag_that_clears_inside_the_window_never_stops_a_load() {
    let mut w = Watch::default();
    let hot = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 1967);
    for round in 0..5 {
        let t = round * 600;
        assert_eq!(w.observe(MS(t), &read(none(), 1967)), None);
        assert_eq!(w.observe(MS(t + 100), &hot), None);
        assert_eq!(w.observe(MS(t + 400), &hot), None);
    }
}

#[test]
fn a_flag_held_for_the_window_stops_a_load() {
    let mut w = Watch::default();
    let hot = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 1967);
    assert_eq!(w.observe(MS(0), &read(none(), 1967)), None);
    assert_eq!(w.observe(MS(100), &hot), None);
    assert_eq!(w.observe(MS(599), &hot), None);
    assert_eq!(
        w.observe(MS(600), &hot).as_deref(),
        Some("the GPU slowed its clocks for heat (mask 0x20, 1967 to 1967 MHz, core 56 °C)")
    );
}

#[test]
fn a_thermal_read_with_a_clock_drop_stops_a_load_at_once() {
    let mut w = Watch::default();
    assert_eq!(w.observe(MS(0), &read(none(), 1967)), None);
    let hot = read(ThrottleReasons::HW_THERMAL_SLOWDOWN, 1200);
    assert_eq!(
        w.observe(MS(20), &hot).as_deref(),
        Some("the GPU slowed its clocks for heat (mask 0x40, 1967 to 1200 MHz, core 56 °C)")
    );
}

#[test]
fn a_small_clock_dip_with_the_flag_is_not_a_drop() {
    let mut w = Watch::default();
    assert_eq!(w.observe(MS(0), &read(none(), 1000)), None);
    let hot = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 900);
    assert_eq!(w.observe(MS(20), &hot), None);
    let lower = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 899);
    assert!(w.observe(MS(40), &lower).is_some());
}

#[test]
fn a_clock_drop_without_the_flag_does_not_stop_a_load() {
    let mut w = Watch::default();
    assert_eq!(w.observe(MS(0), &read(none(), 1967)), None);
    assert_eq!(w.observe(MS(20), &read(none(), 1200)), None);
}

#[test]
fn a_power_cap_alone_never_stops_a_load() {
    let mut w = Watch::default();
    let capped = ThrottleReasons::SW_POWER_CAP
        | ThrottleReasons::HW_SLOWDOWN
        | ThrottleReasons::HW_POWER_BRAKE_SLOWDOWN;
    assert_eq!(w.observe(MS(0), &read(none(), 1967)), None);
    for t in (20..5000).step_by(20) {
        assert_eq!(w.observe(MS(t), &read(capped, 1200)), None);
    }
    assert!(w.notes().is_empty());
}

#[test]
fn a_stop_without_a_clock_prints_the_mask_and_temperature() {
    let mut w = Watch::default();
    let hot = Reading {
        mask: Some(ThrottleReasons::SW_THERMAL_SLOWDOWN | ThrottleReasons::SW_POWER_CAP),
        sm_mhz: None,
        temp_c: Some(72),
    };
    assert_eq!(w.observe(MS(0), &hot), None);
    assert_eq!(
        w.observe(MS(500), &hot).as_deref(),
        Some("the GPU slowed its clocks for heat (mask 0x24, core 72 °C)")
    );
}

#[test]
fn the_cool_down_counts_its_window_from_the_first_clear_read() {
    let mut reads = vec![true; 4].into_iter().chain(std::iter::repeat(false));
    let mut slept = Duration::ZERO;
    let out = wait_clear(
        || Ok(reads.next().unwrap()),
        |d| slept += d,
        Duration::from_secs(60),
    );
    assert_eq!(out.unwrap(), Cleared::Window);
    assert_eq!(slept, MS(200) + WINDOW);
}

#[test]
fn the_cool_down_ends_still_set_when_the_flag_is_set_at_its_cap() {
    let mut slept = Duration::ZERO;
    let out = wait_clear(|| Ok(true), |d| slept += d, Duration::from_secs(2));
    assert_eq!(out.unwrap(), Cleared::StillSet);
    assert_eq!(slept, Duration::from_secs(2));
}

#[test]
fn the_cool_down_ends_short_when_the_flag_clears_just_before_its_cap() {
    let mut n = 0;
    let hot = || {
        n += 1;
        Ok(n <= 36)
    };
    let out = wait_clear(hot, |_| {}, Duration::from_secs(2));
    assert_eq!(out.unwrap(), Cleared::Short);
}

#[test]
fn an_unreadable_flag_cannot_authorize_a_load() {
    let mut reads = 0;
    let hot = || {
        reads += 1;
        if reads < 3 {
            Ok(false)
        } else {
            anyhow::bail!("NVML: injected")
        }
    };
    let out = wait_clear(hot, |_| {}, Duration::from_secs(60));
    assert_eq!(out.unwrap_err().to_string(), "NVML: injected");
}

#[test]
fn an_unreadable_first_clock_turns_the_clock_drop_rule_off_for_the_load() {
    let mut w = Watch::default();
    let blind = |mask| Reading {
        mask: Some(mask),
        sm_mhz: None,
        temp_c: None,
    };
    assert_eq!(w.observe(MS(0), &blind(none())), None);
    let later = read(ThrottleReasons::SW_THERMAL_SLOWDOWN, 100);
    assert_eq!(w.observe(MS(20), &later), None);
    assert!(w
        .notes()
        .iter()
        .any(|n| n.contains("clock-drop rule was off")));
}

#[test]
fn a_load_stops_within_5_degrees_of_the_slowdown_point() {
    assert!(thermal::near_limit(Some(85), Some(90), "slowdown point").is_some());
    assert!(thermal::near_limit(Some(84), Some(90), "slowdown point").is_none());
}
