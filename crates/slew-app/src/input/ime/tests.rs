use super::Composition;

#[test]
fn composition_validates_utf16_ranges_and_replaces_marked_text() {
    let mut field = Composition::default();
    assert!(field.replace(None, "A🎵zhong", Some(3..8)));
    assert_eq!(field.selection, 3..8);
    assert!(!field.replace(Some(1..2), "", None));
    assert!(!field.replace(Some(3..10), "中", None));
    assert!(field.replace(Some(3..8), "中", Some(1..1)));
    assert_eq!(field.selection, 4..4);
    assert_eq!(String::from_utf16(&field.text).unwrap(), "A🎵中");
    assert!(field.replace(None, "中文", None));
    assert_eq!(field.selection, 2..2);
    assert_eq!(String::from_utf16(&field.text).unwrap(), "中文");
}

#[test]
fn commit_and_caret_follow_the_focused_terminal() {
    use super::*;
    use slew_core::{Component, Kind, Point};
    let mut field = Composition::default();
    assert!(field.replace(None, "🎵ab", None));
    assert!(field.commit(Some(0..1), "x").is_none());
    assert_eq!(field.marked_text_range(), Some(0..4));
    assert_eq!(field.text_for_range(2..4).as_deref(), Some("ab"));
    assert_eq!(field.commit(Some(2..4), "中").as_deref(), Some("🎵中"));
    assert_eq!(field.marked_text_range(), None);
    assert_eq!(field.selection(), 0..0);
    let mut m = WorkspaceState::default();
    let bounds = RectF::from_min_size(Default::default(), Vec2F::splat(500.));
    let v = Viewport {
        camera: Default::default(),
        rect: bounds,
    };
    assert!(caret_bounds(&m, v, bounds).is_none());
    let id = m
        .editor
        .session
        .circuit
        .add_component(Component::new(Kind::Keyboard, Point::ZERO));
    m.editor.simulation.keyboard_focus = Some(id);
    assert!(accepts_text_input::<false>(&m, true));
    assert!(!accepts_text_input::<true>(&m, true));
    assert!(!accepts_text_input::<false>(&m, false));
    assert_eq!(
        caret_bounds(&m, v, bounds).unwrap().size(),
        Vec2F::new(1., 16.)
    );
    m.editor.project_error = Some("blocked".into());
    assert!(!accepts_text_input::<false>(&m, true));
}
