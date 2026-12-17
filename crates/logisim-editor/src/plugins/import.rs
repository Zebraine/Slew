//! Validate the destination again after the host decodes a v2.0 raw image.
use crate::{EditSession, SimulationAction, SimulationView};
use logisim_core::plugin::api::presentation::Library;
use logisim_core::{Component, Id, MemoryContents, plugin::api::presentation::MemoryImport};
/// Captured before opening a picker; never resolve an import by a reused component ID alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginImportTarget {
    circuit: Id,
    root: Id,
    path: Vec<Id>,
    component: Component,
    index: usize,
    import: MemoryImport,
}
impl PluginImportTarget {
    pub fn import(&self) -> &MemoryImport {
        &self.import
    }

    pub fn capture(
        session: &EditSession,
        view: &SimulationView,
        libraries: &[Library],
        component: Id,
        index: usize,
    ) -> Option<Self> {
        let c = session.circuit.component(component)?;
        let import = super::metadata(libraries, c)?.imports.get(index)?;
        if c.plugin.as_ref()?.tool.id != import.tool || view.plugin_errors.contains_key(&component)
        {
            return None;
        }
        Some(Self {
            circuit: session.context.active,
            root: session.context.root,
            path: session.context.path.clone(),
            component: c.clone(),
            index,
            import: import.clone(),
        })
    }

    pub fn complete(
        &self,
        session: &EditSession,
        view: &SimulationView,
        libraries: &[Library],
        contents: &MemoryContents,
    ) -> Option<SimulationAction> {
        let current = Self::capture(session, view, libraries, self.component.id, self.index)?;
        if &current != self {
            return None;
        }
        Some(SimulationAction::PluginAction {
            id: self.component.id,
            action: self.import.action.clone(),
            argument: argument(&self.import, contents)?,
        })
    }
}

fn argument(import: &MemoryImport, contents: &MemoryContents) -> Option<String> {
    use std::fmt::Write;
    if !(2..=8).contains(&import.address_bits)
        || !(1..=32).contains(&import.data_bits)
        || import.argument_prefix.len() > 64
    {
        return None;
    }
    let mut argument = import.argument_prefix.clone();
    for i in 0..1u32 << import.address_bits {
        if i > 0 {
            argument.push(' ');
        }
        write!(argument, "{:x}", contents.get(i)).ok()?;
        if argument.len() > 1024 {
            return None;
        }
    }
    Some(argument)
}

#[cfg(test)]
mod tests;
