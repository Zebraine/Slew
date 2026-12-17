use super::*;
#[test]
fn font_defaults_follow_label_support_for_all_builtin_tools() {
    use crate::{Settings, Workspace, editor::Tool};
    use logisim_core::{Component, Point};

    let mut app = Workspace::default();
    for size in [None, Some(24)] {
        app.apply_settings(Settings {
            default_font_family: crate::FontPreset::Serif,
            default_font_bold: true,
            default_font_italic: true,
            default_font_size: size,
            ..app.preferences()
        });
        for &kind in groups().iter().flat_map(|group| &group.tools) {
            app.editor.set_tool(Tool::Place(kind));
            let mut expected = Component::new(kind, Point::ZERO).font;
            if kind.has_label() {
                expected.family = "Serif".into();
                expected.bold = true;
                expected.italic = true;
                expected.size = size.unwrap_or(expected.size);
            }
            assert_eq!(app.editor.template.font, expected, "{kind:?}, {size:?}");
        }
    }
}
