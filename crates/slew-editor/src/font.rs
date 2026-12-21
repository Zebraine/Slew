//! Document font requests in logical points. Frontends own font resources and fallback.
use slew_core::ArtworkFont;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FontFamily {
    Proportional,
    Serif,
    Monospace,
    Named(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: FontFamily,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}
impl Font {
    pub const fn proportional(size: f32) -> Self {
        Self {
            family: FontFamily::Proportional,
            size,
            bold: false,
            italic: false,
        }
    }
    pub fn monospace(size: f32) -> Self {
        Self {
            family: FontFamily::Monospace,
            ..Self::proportional(size)
        }
    }

    pub fn artwork(font: &ArtworkFont, zoom: f32) -> Self {
        let family = if font.family.eq_ignore_ascii_case("serif") {
            FontFamily::Serif
        } else if font.family.eq_ignore_ascii_case("monospace")
            || font.family.eq_ignore_ascii_case("monospaced")
        {
            FontFamily::Monospace
        } else if font.family.is_empty()
            || font.family.eq_ignore_ascii_case("dialog")
            || font.family.eq_ignore_ascii_case("sansserif")
        {
            FontFamily::Proportional
        } else {
            FontFamily::Named(Arc::from(font.family.as_str()))
        };
        Self {
            family,
            size: f32::from(font.size) * zoom,
            bold: font.bold,
            italic: font.italic,
        }
    }
}
