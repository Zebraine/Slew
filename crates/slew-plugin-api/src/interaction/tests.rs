use super::*;

#[test]
fn keyboard_capabilities_and_event_wire_format_are_independent() {
    let legacy = r#"{"tool":"keyboard","action":"key","keys":["A"]}"#;
    let game: Keyboard = serde_json::from_str(legacy).unwrap();
    assert!(!game.text);
    assert_eq!(serde_json::to_string(&game).unwrap(), legacy);
    let console = Keyboard {
        keys: vec![],
        text: true,
        ..game.clone()
    };
    for (wire, for_game, for_console) in [
        (r#"{"type":"key","key":"A","pressed":false}"#, true, false),
        (r#"{"type":"key","key":"Z","pressed":true}"#, false, false),
        (r#"{"type":"text","text":"Hello 世界"}"#, false, true),
        (r#"{"type":"special","key":"Tab"}"#, false, true),
        (r#"{"type":"ctrl","key":"C"}"#, false, true),
        (r#"{"type":"release_all"}"#, true, true),
    ] {
        let event: InputEvent = serde_json::from_str(wire).unwrap();
        assert_eq!(event.argument(), wire);
        assert_eq!(event.validate_for(&game).is_ok(), for_game);
        assert_eq!(event.validate_for(&console).is_ok(), for_console);
    }
    for key in Key::ALL {
        assert_eq!(
            InputEvent::Ctrl { key }.validate_for(&console).is_ok(),
            key.name().len() == 1
        );
    }
    let full = "🦀".repeat(64);
    InputEvent::Text { text: full.clone() }
        .validate_for(&console)
        .unwrap();
    for text in [String::new(), "a\0b".into(), full + "!"] {
        assert!(InputEvent::Text { text }.validate_for(&console).is_err());
    }
    for invalid in [
        r#"{"type":"special","key":"PageUp"}"#,
        r#"{"type":"ctrl","key":"C","pressed":true}"#,
        r#"{"type":"text","text":"hi","key":"A"}"#,
    ] {
        assert!(serde_json::from_str::<InputEvent>(invalid).is_err());
    }
}
