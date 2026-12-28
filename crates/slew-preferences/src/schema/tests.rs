use super::*;
use serde_json::json;

fn config(version: u32, hz: u32) -> File {
    serde_json::from_value(json!({"version":version,"simulation":{"tick_hz":hz}})).unwrap()
}

#[test]
fn unlimited_is_distinct_from_the_default_and_requires_v21() {
    assert_eq!(CONFIG_VERSION, 21);
    assert_eq!(TickHz::default().hz().unwrap().get(), 4);
    assert_eq!(TickHz::new(0), Some(TickHz::UNLIMITED));
    assert!(TickHz::UNLIMITED.is_unlimited());
    assert_eq!(TickHz::UNLIMITED.hz(), None);
    assert!(TickHz::new(MAX_TICK_HZ + 1).is_none());
    for version in 1..=20 {
        assert_eq!(
            config(version, 0).validate(),
            Err("Invalid tick frequency.")
        );
    }
    let file = config(21, 0);
    assert_eq!(file.validate().unwrap().1, TickHz::UNLIMITED);
    let saved = serde_json::to_value(file.portable()).unwrap();
    assert_eq!(saved["version"], 21);
    assert_eq!(saved["simulation"]["tick_hz"], 0);
    let loaded: File = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.validate().unwrap().1, TickHz::UNLIMITED);
    assert!(config(21, MAX_TICK_HZ + 1).validate().is_err());
}

#[test]
fn earlier_preferences_keep_paced_rates_on_upgrade() {
    for version in 1..=20 {
        for hz in [1, 37, MAX_TICK_HZ] {
            let file = config(version, hz);
            assert_eq!(file.validate().unwrap().1.hz().unwrap().get(), hz);
            let upgraded = file.portable();
            assert_eq!(upgraded.version, 21);
            assert_eq!(upgraded.simulation.tick_hz, hz);
        }
    }
}
