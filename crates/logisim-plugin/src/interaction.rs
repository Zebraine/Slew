//! Generic lookup of validated interaction metadata.
use super::*;
#[cfg(test)]
mod tests;
impl Registry {
    pub fn wall_clock_binding(
        &self,
        component: &Component,
    ) -> Option<&logisim_plugin_api::wall_clock::ClockBinding> {
        let plugin = self.plugin(component).ok()?;
        let binding = plugin
            .wall_clock
            .clocks
            .iter()
            .find(|c| c.tool == component.tool.id)?;
        plugin.check_component(component).ok()?;
        Some(binding)
    }
    pub fn keyboard(
        &self,
        component: &Component,
    ) -> Option<&logisim_plugin_api::interaction::Keyboard> {
        let plugin = self.plugin(component).ok()?;
        plugin.check_component(component).ok()?;
        plugin
            .interaction
            .keyboards
            .iter()
            .find(|k| k.tool == component.tool.id)
    }
}
