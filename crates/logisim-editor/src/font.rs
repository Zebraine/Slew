//! Document font requests in logical points. Frontends own font resources and fallback.
use logisim_core::ArtworkFont;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFamily {
    Proportional,
    Serif,
    Monospace,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub family: FontFamily,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}
impl Font {
    pub fn artwork(font: &ArtworkFont, zoom: f32) -> Self {
        let family = if font.family.eq_ignore_ascii_case("serif") {
            FontFamily::Serif
        } else if font.family.to_ascii_lowercase().contains("mono") {
            FontFamily::Monospace
        } else {
            FontFamily::Proportional
        };
        Self {
            family,
            size: f32::from(font.size) * zoom,
            bold: font.bold,
            italic: font.italic,
        }
    }
}
