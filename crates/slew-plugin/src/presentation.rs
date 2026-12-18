use super::*;
use slew_plugin_api::presentation::{self, Presentation};
pub(super) fn load(
    instance: &backend::Instance,
    store: &mut Store,
) -> Result<Option<TypedFunc<(), u64>>> {
    metadata::load(
        instance,
        store,
        "slew_ui_version",
        "slew_ui",
        presentation::VERSION,
    )
}
impl Instance {
    pub(super) fn presentation(&mut self) -> Result<Presentation> {
        metadata::read(&mut self.store, &self.memory, FUEL, self.ui.as_ref())
    }
}
#[cfg(test)]
mod tests;
