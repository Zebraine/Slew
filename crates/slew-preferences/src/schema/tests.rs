use super::*;
use serde_json::json;

fn config(version: u32, hz: u32) -> File {
    serde_json::from_value(json!({"version":version,"simulation":{"tick_hz":hz}})).unwrap()
}

#[test]
fn unlimited_is_distinct_from_the_default_and_requires_v21() {
    assert_eq!(CONFIG_VERSION, 24);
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
    assert_eq!(saved["version"], CONFIG_VERSION);
    assert_eq!(saved["simulation"]["tick_hz"], 0);
    let loaded: File = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.validate().unwrap().1, TickHz::UNLIMITED);
    assert!(config(21, MAX_TICK_HZ + 1).validate().is_err());
}

#[test]
fn earlier_preferences_keep_paced_rates_on_upgrade() {
    for version in 1..=21 {
        for hz in [1, 37, MAX_TICK_HZ] {
            let file = config(version, hz);
            assert_eq!(file.validate().unwrap().1.hz().unwrap().get(), hz);
            let upgraded = file.portable();
            assert_eq!(upgraded.version, CONFIG_VERSION);
            assert_eq!(upgraded.simulation.tick_hz, hz);
        }
    }
}

#[test]
fn library_search_paths_require_v22_and_reject_invalid_sections() {
    for version in 1..=21 {
        let old = config(version, 4);
        old.validate_local().unwrap();
        assert!(old.libraries.unwrap_or_default().directories.is_empty());
        let file: File = serde_json::from_value(json!({"version":version,"libraries":{}})).unwrap();
        assert!(file.validate().is_err());
    }
    for bad in [
        json!(null),
        json!([]),
        json!({"unknown":[]}),
        json!({"directories":null}),
        json!({"directories":[""]}),
        json!({"directories":["  "]}),
        json!({"directories":["a\tb"]}),
        json!({"directories":["a","a"]}),
        json!({"directories":["λ".repeat(513)]}),
        json!({"directories":(0..17).map(|i| i.to_string()).collect::<Vec<_>>()}),
    ] {
        let v = json!({"version":22, "libraries":bad});
        assert!(
            !serde_json::from_value::<File>(v).is_ok_and(|f| f.validate_local().is_ok()),
            "{bad}"
        );
    }
    let mut paths = (0..15).map(|i| format!("/mnt/{i}")).collect::<Vec<_>>();
    paths.push("λ".repeat(512));
    let file: File =
        serde_json::from_value(json!({"version":22,"libraries":{"directories":paths}})).unwrap();
    file.validate_local().unwrap();
    assert_eq!(file.libraries.as_ref().unwrap().directories, paths);
    assert!(file.portable().libraries.is_none());
}

#[test]
fn repositories_are_ordered_distinct_remote_references_since_v23() {
    assert_eq!(Libraries::default().repositories, ["Zebraine/slew-plugins"]);
    for current in [File::default(), config(23, 4)] {
        assert_eq!(current.resolved_libraries(), Libraries::default());
    }
    for version in 1..=22 {
        for value in [json!([]), json!(["a/b"])] {
            let explicit: File = serde_json::from_value(
                json!({"version":version, "libraries":{"repositories":value}}),
            )
            .unwrap();
            assert!(explicit.validate_local().is_err());
        }
        let old = config(version, 4);
        old.validate_local().unwrap();
        assert!(old.resolved_libraries().repositories.is_empty());
    }
    let file = |version, repositories: serde_json::Value| {
        serde_json::from_value::<File>(json!({
            "version":version, "libraries":{"repositories":repositories,"directories":["/offline"]}
        }))
    };
    let removed = file(23, json!([])).unwrap();
    removed.validate_local().unwrap();
    assert!(removed.resolved_libraries().repositories.is_empty());
    let mut references = (0..14)
        .map(|i| format!("org/plugins@v{i}"))
        .collect::<Vec<_>>();
    references.extend(["https://example.org/path/index".into(), "org/plugin".into()]);
    let valid = file(23, json!(references)).unwrap();
    valid.validate_local().unwrap();
    let restored: File = serde_json::from_slice(&serde_json::to_vec(&valid).unwrap()).unwrap();
    assert_eq!(restored.resolved_libraries().repositories, references);
    assert_eq!(
        restored.libraries.as_ref().unwrap().directories,
        ["/offline"]
    );
    assert!(restored.portable().libraries.is_none());
    references.push("org/extra".into());
    for invalid in [
        json!(null),
        json!({}),
        json!([""]),
        json!(["a/b", "a/b"]),
        json!([
            "a/b",
            "https://github.com/a/b/releases/latest/download/slew-plugins.json"
        ]),
        json!(["./b"]),
        json!(["a/b@.."]),
        json!(["a/b@x/y"]),
        json!(["http://127.0.0.1"]),
        json!(["file:///tmp/foo"]),
        json!(["https://user@host"]),
        json!(["https://host/#"]),
        json!(references),
    ] {
        assert!(
            !file(23, invalid.clone()).is_ok_and(|f| f.validate_local().is_ok()),
            "{invalid}"
        );
    }
}
