//! Plugin-declared interaction and presentation metadata.
pub mod import;
pub mod keyboard;
pub use import::PluginImportTarget;
pub use keyboard::PluginInputTarget;
use logisim_core::{
    Component,
    plugin::api::presentation::{Library, Presentation},
};
pub fn text<'a>(metadata: Option<&'a Presentation>, label: &'a str) -> &'a str {
    metadata.map_or(label, |m| {
        m.text(crate::i18n::current_language().code(), label)
    })
}
pub fn metadata<'a>(libraries: &'a [Library], c: &Component) -> Option<&'a Presentation> {
    let p = c.plugin.as_ref()?;
    libraries
        .iter()
        .find(|l| l.manifest.id == p.plugin && l.manifest.version == p.version)
        .map(|l| &l.presentation)
}
