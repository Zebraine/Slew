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
