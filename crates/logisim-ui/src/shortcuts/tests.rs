use super::*;

#[test]
fn persisted_key_names_round_trip_every_desktop_key() {
    for &key in Key::ALL {
        let chord = Chord::from_event(key, Modifiers::NONE, false);
        let parsed = chord.to_string().parse::<Chord>();
        if Chord::is_modifier(key) {
            assert!(parsed.is_err());
            assert_eq!(
                Shortcuts::default().bind(Command::Save, chord),
                Err(Conflict::Fixed)
            );
        } else {
            assert_eq!(parsed, Ok(chord), "{key:?}");
        }
    }
}
