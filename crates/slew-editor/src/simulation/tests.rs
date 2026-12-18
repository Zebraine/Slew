use super::*;
#[test]
fn hex_input_rejects_overflow_and_preserves_full_u32() {
    assert_eq!(parse_input("0xA", 4), Some(10));
    assert_eq!(parse_input("10", 4), None);
    assert_eq!(parse_input("FFFFFFFF", 32), Some(u32::MAX));
    assert_eq!(parse_input("100000000", 32), None);
    assert_eq!(parse_input("X", 4), None);
    assert_eq!(parse_input("-1", 4), None);
}

#[test]
fn telemetry_separates_target_and_measured_rates_and_status_prioritizes_faults() {
    let mut view = SimulationView {
        enabled: true,
        has_clocks: true,
        automatic_ticks: true,
        tick_hz: 2048,
        actual_tick_hz: 1536.,
        pending: 2,
        ..Default::default()
    };
    assert_eq!(
        view.telemetry().map(|(label, _)| label),
        ["UI: — FPS", "Target: 2k Hz", "Actual: 1.5k Hz"]
    );
    assert!(view.clock_running() && !view.can_tick());
    assert_eq!(view.status(), "Running · 2 pending");
    view.plugin_error_count = 1;
    assert_eq!(view.status(), "Error · 1 plugin error(s)");
    view.limited = true;
    assert_eq!(view.status(), "Propagation limit — paused");
    assert!(!view.clock_running());
}
