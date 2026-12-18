//! Focus and ordered, instance-bound input for plugin-declared keyboard interactions.
use crate::{
    EditSession, SimulationAction, SimulationView,
    input::{KeyEvent, KeyId},
};
use logisim_core::{
    Id, Project,
    plugin::api::{
        self,
        interaction::{InputEvent, Key, Keyboard, MAX_TEXT_BYTES, SpecialKey},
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

    pub fn text(&self, input: &str, actions: &mut Vec<SimulationAction>) -> bool {
        if !self.target.binding.text || input.is_empty() || input.contains('\0') {
            return false;
        }
        // Native input may echo control characters already sent on key-down.
        let mut text = String::new();
        for ch in input.chars().filter(|ch| !ch.is_control()) {
            if text.len() + ch.len_utf8() > MAX_TEXT_BYTES {
                actions.push(self.target.action(InputEvent::Text {
                    text: std::mem::take(&mut text),
                }));
            }
            text.push(ch);
        }
        if !text.is_empty() {
            actions.push(self.target.action(InputEvent::Text { text }));
        }
        true
    }

    pub fn handle(&mut self, event: KeyEvent, actions: &mut Vec<SimulationAction>) -> KeyResponse {
        let binding = &self.target.binding;
        let mods = event.modifiers;
        let plain = !mods.ctrl && !mods.alt && !mods.command;
        let release = if binding.text {
            event.key == KeyId::Named("Escape") && mods.shift && plain
        } else {
            matches!(event.key, KeyId::Named("Escape" | "Tab"))
        };
        if event.pressed && release {
            return KeyResponse::Release;
        }
        if binding.text
            && event.pressed
            && mods.ctrl
            && !mods.alt
            && !mods.command
            && let Some(key) = Key::ALL
                .into_iter()
                .find(|k| k.is_letter() && logical_key(*k) == event.key)
        {
            actions.push(self.target.action(InputEvent::Ctrl { key }));
            return KeyResponse::Consumed;
        }
        // Explicit transitions own the press and matching release in mixed bindings.
        let Some(key) = binding
            .keys
            .iter()
            .copied()
            .find(|&k| logical_key(k) == event.key)
        else {
            if binding.text
                && event.pressed
                && plain
                && let Some(key) = special_key(event.key)
            {
                actions.push(self.target.action(InputEvent::Special { key }));
                return KeyResponse::Consumed;
            }
            return KeyResponse::Pass;
        };
        // A modifier pressed after key-down must not swallow the matching key-up.
        if !event.pressed && self.held.remove(&key) {
            actions.push(self.target.action(InputEvent::Key {
                key,
                pressed: false,
            }));
        } else if !plain {
            return KeyResponse::Pass;
        } else if event.pressed && !event.repeat && self.held.insert(key) {
            actions.push(self.target.action(InputEvent::Key { key, pressed: true }));
        }
        KeyResponse::Consumed
    }
}

fn special_key(key: KeyId) -> Option<SpecialKey> {
    Some(match key {
        KeyId::Named("Enter") => SpecialKey::Enter,
        KeyId::Named("Backspace") => SpecialKey::Backspace,
        KeyId::Named("Tab") => SpecialKey::Tab,
        KeyId::Named("Escape") => SpecialKey::Escape,
        KeyId::Named("Delete") => SpecialKey::Delete,
        KeyId::Named("Home") => SpecialKey::Home,
        KeyId::Named("End") => SpecialKey::End,
        KeyId::Named("Up") => SpecialKey::ArrowUp,
        KeyId::Named("Down") => SpecialKey::ArrowDown,
        KeyId::Named("Left") => SpecialKey::ArrowLeft,
        KeyId::Named("Right") => SpecialKey::ArrowRight,
        _ => return None,
    })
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
