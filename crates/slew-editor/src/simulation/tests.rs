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
        tick_hz: TickHz::new(2048).unwrap(),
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

#[test]
fn unlimited_targets_are_localized_and_measured_rates_use_binary_units() {
    assert_eq!(SimulationView::default().tick_hz.get(), 4);
    assert_eq!(frequency::format_actual(1023.0), "1023.0");
    assert_eq!(frequency::format_actual(1024.0), "1.0k");
    assert_eq!(frequency::format_actual(1_048_576.0), "1.0M");
    let view = SimulationView {
        tick_hz: TickHz::UNLIMITED,
        actual_tick_hz: 1_572_864.0,
        ..Default::default()
    };
    assert_eq!(view.telemetry()[1].0, "Target: Unlimited");
    assert_eq!(view.telemetry()[2].0, "Actual: 1.5M Hz");
    crate::i18n::with_language(crate::Language::SimplifiedChinese, || {
        assert_eq!(view.telemetry()[1].0, "目标：无限制");
        assert_eq!(view.telemetry()[2].0, "实际：1.5M Hz");
    });
}
