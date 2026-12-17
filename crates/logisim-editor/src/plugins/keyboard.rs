//! Focus and ordered, instance-bound input for plugin-declared keyboard interactions.
use crate::{
    EditSession, SimulationAction, SimulationView,
    input::{KeyEvent, KeyId},
};
use logisim_core::{
    Id, Project,
    plugin::api::{
        self,
        interaction::{InputEvent, Key, Keyboard},
        presentation::Library,
    },
};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInputTarget {
    pub root: Id,
    pub circuit: Id,
    pub path: Vec<Id>,
    pub id: Id,
    pub component: Arc<api::Component>,
    pub binding: Keyboard,
}
impl PluginInputTarget {
    pub fn matches(&self, project: &Project, root: Id, circuit: Id, path: &[Id]) -> bool {
        self.root == root
            && self.circuit == circuit
            && self.path == path
            && project
                .circuit(circuit)
                .and_then(|c| c.circuit.component(self.id))
                .and_then(|c| c.plugin.as_ref())
                == Some(self.component.as_ref())
    }
    fn action(&self, event: InputEvent) -> SimulationAction {
        SimulationAction::PluginInput {
            target: Box::new(self.clone()),
            event,
        }
    }
}
pub struct Focus {
    pub target: PluginInputTarget,
    held: BTreeSet<Key>,
}
pub fn binding<'a>(libraries: &'a [Library], c: &logisim_core::Component) -> Option<&'a Keyboard> {
    let p = c.plugin.as_ref()?;
    libraries
        .iter()
        .find(|l| {
            l.manifest.id == p.plugin
                && l.manifest.version == p.version
                && l.manifest.tools.contains(&p.tool)
        })?
        .interaction
        .keyboards
        .iter()
        .find(|k| k.tool == p.tool.id)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyResponse {
    Pass,
    Consumed,
    Release,
}

impl Focus {
    pub fn capture(
        session: &EditSession,
        view: &SimulationView,
        id: Id,
        libraries: &[Library],
    ) -> Option<Self> {
        if view.plugin_errors.contains_key(&id) {
            return None;
        }
        let c = session.circuit.component(id)?;
        Some(Self {
            target: PluginInputTarget {
                root: session.context.root,
                circuit: session.context.active,
                path: session.context.path.clone(),
                id,
                component: Arc::new(c.plugin.clone()?),
                binding: binding(libraries, c)?.clone(),
            },
            held: BTreeSet::new(),
        })
    }

    pub fn is_current(
        &self,
        session: &EditSession,
        view: &SimulationView,
        libraries: &[Library],
    ) -> bool {
        let t = &self.target;
        t.root == session.context.root
            && t.circuit == session.context.active
            && t.path == session.context.path
            && !view.plugin_errors.contains_key(&t.id)
            && session.circuit.component(t.id).is_some_and(|c| {
                c.plugin.as_ref() == Some(t.component.as_ref())
                    && binding(libraries, c) == Some(&t.binding)
            })
    }

    pub fn release(self) -> SimulationAction {
        self.target.action(InputEvent::ReleaseAll {})
    }

    pub fn handle(&mut self, event: KeyEvent, actions: &mut Vec<SimulationAction>) -> KeyResponse {
        if event.pressed && matches!(event.key, KeyId::Named("Escape" | "Tab")) {
            return KeyResponse::Release;
        }
        let Some(key) = self
            .target
            .binding
            .keys
            .iter()
            .copied()
            .find(|&k| logical_key(k) == event.key)
        else {
            return KeyResponse::Pass;
        };
        // A modifier pressed after key-down must not swallow the matching key-up.
        let mods = event.modifiers;
        if !event.pressed && self.held.remove(&key) {
            actions.push(self.target.action(InputEvent::Key {
                key,
                pressed: false,
            }));
        } else if mods.command || mods.ctrl || mods.alt {
            return KeyResponse::Pass;
        } else if event.pressed && !event.repeat && self.held.insert(key) {
            actions.push(self.target.action(InputEvent::Key { key, pressed: true }));
        }
        KeyResponse::Consumed
    }
}

fn logical_key(key: Key) -> KeyId {
    KeyId::Named(match key {
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        _ => key.name(),
    })
}

#[cfg(test)]
mod tests;
