mod explorer;
use super::{Action, LayoutTab, WorkspaceState};
pub use explorer::*;
use slew_core::{Id, Kind};
use slew_editor::i18n::tr;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
};
#[derive(Default)]
pub struct Navigation {
    queries: [String; 2],
    pub focused: Option<usize>,
    pub error: Option<String>,
    pub rows: RefCell<Vec<Action>>,
    pub reveal: Cell<Option<Id>>,
    pub toggled: BTreeSet<String>,
}
impl Navigation {
    pub fn query(&self, tab: LayoutTab) -> &str {
        &self.queries[tab as usize]
    }
    /// Returns true when the shell should scroll search results to the top.
    pub fn set_query(&mut self, tab: LayoutTab, s: String) -> bool {
        if self.query(tab) == s {
            return false;
        }
        self.focused = None;
        self.queries[tab as usize] = s;
        self.toggled.retain(|k| !k.starts_with("search/"));
        !self.query(tab).is_empty()
    }
    pub fn reveal(&mut self, m: &WorkspaceState) {
        self.focused = None;
        let active = m.editor.session.context.active;
        if let Some(lib) = m.groups.iter().find(|g| g.circuits.contains(&active)) {
            self.toggled.insert(format!("lib/{}", lib.circuits[0]));
        }
        if let Some(banner) = m.library_banner() {
            self.toggled.insert(format!("native/{}", banner.library_id));
        }
        self.reveal.set(Some(active));
    }
    pub fn begin(&self) {
        self.rows.borrow_mut().clear()
    }
    pub fn add(&self, a: Action) -> usize {
        let mut rows = self.rows.borrow_mut();
        rows.push(a);
        rows.len() - 1
    }
    pub fn toggle(&mut self, k: String) {
        if !self.toggled.remove(&k) {
            self.toggled.insert(k);
        }
    }
}
pub fn matches(name: &str, q: &str) -> bool {
    q.is_empty() || name.to_lowercase().contains(q)
}
pub fn builtin(k: Kind, group: &str, q: &str) -> bool {
    [k.name(), tr(k.name()), group, tr(group)]
        .into_iter()
        .any(|name| matches(name, q))
}

pub enum Key {
    Ignore,
    Handled,
    FocusCanvas,
    Reveal(usize),
    Rename(Id),
    Dispatch(Action),
}
impl Navigation {
    pub fn prepare_rename(&mut self, m: &WorkspaceState, id: Id) -> Option<String> {
        let circuit = m.editor.session.project.circuit(id)?;
        if circuit.is_read_only() {
            return None;
        }
        let name = circuit.name.clone();
        let tab = LayoutTab::Circuits;
        if !matches(&name, &self.query(tab).to_lowercase()) {
            self.set_query(tab, String::new());
        }
        if let Some(lib) = m.groups.iter().find(|g| g.circuits.contains(&id)) {
            let k = format!("lib/{}", lib.circuits[0]);
            self.toggled.remove(&format!("search/{k}"));
            self.toggled.insert(k);
        }
        self.reveal.set(Some(id));
        self.error = None;

        Some(name)
    }
    pub fn key(
        &mut self,
        m: &WorkspaceState,
        tab: LayoutTab,
        key: &str,
        has_focus: bool,
        mac: bool,
    ) -> Key {
        use slew_editor::project::CircuitCommand;
        let focused = self.focused.filter(|_| has_focus);
        let current = focused.and_then(|n| self.rows.borrow().get(n).cloned());
        if key == "f2" && focused.is_none() {
            let scope = if m.editor.session.context.appearance_mode {
                slew_preferences::shortcuts::Scope::Appearance
            } else {
                slew_preferences::shortcuts::Scope::Canvas
            };
            if m.settings
                .shortcuts
                .command(
                    slew_editor::shortcuts::Chord::from_key("F2", false, false, false, false),
                    scope,
                    mac,
                )
                .is_some()
            {
                return Key::Ignore;
            }
        }

        if key == "f2" && tab == LayoutTab::Circuits {
            let id = match current {
                Some(Action::Open(id, _)) => id,
                None => m.editor.session.context.active,
                _ => return Key::Handled,
            };
            return Key::Rename(id);
        }
        let Some(n) = focused else { return Key::Ignore };
        let len = self.rows.borrow().len();
        let idx = match (key, current) {
            ("down", _) => (n + 1).min(len.saturating_sub(1)),
            ("up", _) => n.saturating_sub(1),
            ("escape", _) => {
                self.focused = None;
                return Key::FocusCanvas;
            }
            ("delete", Some(Action::Open(id, _))) => {
                return Key::Dispatch(Action::Project(id, CircuitCommand::Remove));
            }
            ("enter" | "space", Some(Action::Group(k))) => {
                self.toggle(k);
                n
            }
            ("enter" | "space", Some(action)) => return Key::Dispatch(action),
            ("left" | "right", Some(Action::Group(k))) => {
                let expanded = k.starts_with("search/") ^ self.toggled.contains(&k);
                if expanded != (key == "right") {
                    self.toggle(k)
                }
                n
            }
            ("left", _) => self
                .rows
                .borrow()
                .iter()
                .take(n)
                .enumerate()
                .filter(|(_, r)| matches!(r, Action::Group(_)))
                .map(|(i, _)| i)
                .next_back()
                .unwrap_or(n),
            _ => return Key::Ignore,
        };

        self.focused = Some(idx);
        Key::Reveal(idx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_is_scoped_and_matches_localized_groups() {
        let mut n = Navigation::default();
        n.set_query(LayoutTab::Circuits, "AND".into());
        n.set_query(LayoutTab::Components, "布线".into());
        assert!(matches(
            "my AND circuit",
            &n.query(LayoutTab::Circuits).to_lowercase()
        ));
        assert!(!matches("my AND circuit", n.query(LayoutTab::Components)));
        slew_editor::i18n::with_language(slew_editor::Language::SimplifiedChinese, || {
            let q = tr("Wiring");
            assert_ne!(q, "Wiring");
            assert!(builtin(Kind::Pin, "Wiring", q));
            assert!(!builtin(Kind::Text, "Base", q));
            assert!(builtin(Kind::Pin, "Wiring", "pin"))
        })
    }

    #[test]
    fn catalogue_keys_choose_visible_rows_and_preserve_command_focus() {
        let m = WorkspaceState::default();
        let id = m.editor.session.context.active;
        let mut n = Navigation::default();
        n.add(Action::Group("local".into()));
        n.add(Action::Open(id, false));
        n.focused = Some(0);
        let tab = LayoutTab::Circuits;
        assert!(matches!(
            n.key(&m, tab, "right", true, false),
            Key::Reveal(0)
        ));
        assert!(n.toggled.contains("local"));
        assert!(matches!(
            n.key(&m, tab, "down", true, false),
            Key::Reveal(1)
        ));
        assert!(matches!(n.key(&m,tab,"f2",true,false),Key::Rename(target) if target==id));
        assert!(matches!(
            n.key(&m, tab, "delete", false, false),
            Key::Ignore
        ));
        assert!(matches!(
            n.key(&m, tab, "left", true, false),
            Key::Reveal(0)
        ));
        assert!(matches!(
            n.key(&m, tab, "escape", true, false),
            Key::FocusCanvas
        ));
        assert!(n.focused.is_none());
    }
}
