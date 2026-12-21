//! A stack of menu descriptors. Rune resolves anchors against the presented
//! rows, including their scroll transforms, at layout time.
use crate::{MAC, State};
use rune::{Key, Tx};
use slew_app::{
    menus::{self, Item, Trigger},
    workspace::{Action, WorkspaceExt},
};
use slew_editor::i18n::with_language;

const FLYOUT: rune::WakeKey = rune::WakeKey::new(5);

pub struct Popup {
    pub trigger: Option<Trigger>,
    pub at: [f32; 2],
    pub levels: Vec<MenuLevel>,
    pending: Option<(usize, usize, f64)>,
}

pub struct MenuLevel {
    pub items: Vec<Item>,
    pub cursor: Option<usize>,
    pub scroll: f32,
}

fn enabled(i: &Item) -> bool {
    i.enabled && !i.label.is_empty()
}

impl MenuLevel {
    fn new(items: Vec<Item>, keyboard: bool) -> Self {
        let cursor = if keyboard {
            items.iter().position(enabled)
        } else {
            None
        };
        Self {
            items,
            cursor,
            scroll: 0.,
        }
    }
    fn navigate(&mut self, key: &Key) {
        let n = self.items.len();
        let back = matches!(key, Key::Up | Key::End);
        let start = match (key, self.cursor) {
            (Key::Down, Some(i)) => i + 1,
            (Key::Up, Some(i)) => i + n - 1,
            _ if back => n.saturating_sub(1),
            _ => 0,
        };
        self.cursor = (0..n)
            .map(|offset| {
                if back {
                    (start + n - offset) % n
                } else {
                    (start + offset) % n
                }
            })
            .find(|&i| enabled(&self.items[i]));
    }
}

pub fn row_key(depth: usize, index: usize) -> String {
    format!("menuRow-{depth}-{index}")
}

impl Popup {
    pub fn new(trigger: Option<Trigger>, items: Vec<Item>, at: [f32; 2]) -> Self {
        Self {
            trigger,
            at,
            pending: None,
            levels: vec![MenuLevel::new(items, false)],
        }
    }

    pub fn bar(&self) -> Option<usize> {
        match self.trigger {
            Some(Trigger::Bar(i)) => Some(i),
            _ => None,
        }
    }
    // Selecting a branch never dispatches its Popup action as a new root.
    fn select(&mut self, depth: usize, index: usize, activate: bool) -> Option<Action> {
        self.pending = None;
        let level = self.levels.get(depth)?;
        let item = level.items.get(index)?;
        let cursor = enabled(item).then_some(index);
        if level.cursor == cursor
            && !activate
            && matches!(item.action, Action::Popup(_))
            && cursor.is_some()
            && self.levels.len() > depth + 1
        {
            return None;
        }
        let action = cursor.map(|_| item.action.clone());
        self.levels[depth].cursor = cursor;
        self.levels.truncate(depth + 1);
        match action {
            Some(Action::Popup(children)) => {
                self.levels.push(MenuLevel::new(children, activate));
                None
            }
            leaf if activate => leaf,
            _ => None,
        }
    }
}

impl State {
    pub fn bar_index(&self) -> Option<usize> {
        self.popup.as_ref().and_then(Popup::bar)
    }
    pub fn switch_bar(&mut self, i: usize, keyboard: bool) {
        let trigger = Trigger::Bar(i);
        let items = with_language(self.m.language(), || {
            menus::menu_items(&self.m, &self.doc, MAC, trigger)
        });
        self.popup = Some(Popup {
            trigger: Some(trigger),
            at: [0.; 2],
            pending: None,
            levels: vec![MenuLevel::new(items, keyboard)],
        });
    }
    pub fn hover_menu(&mut self, depth: usize, index: usize, reduced: bool, tx: &mut Tx) {
        let Some(p) = &mut self.popup else { return };
        let Some(level) = p.levels.get(depth) else {
            return;
        };
        let Some(item) = level.items.get(index) else {
            return;
        };
        if !reduced && enabled(item) && matches!(item.action, Action::Popup(_)) {
            if level.cursor == Some(index) && (p.levels.len() > depth + 1 || p.pending.is_some()) {
                return;
            }
            p.levels.truncate(depth + 1);
            p.levels[depth].cursor = Some(index);
            let due = tx.clock() + 0.150;
            p.pending = Some((depth, index, due));
            tx.wake_at_key(FLYOUT, due);
        } else {
            self.menu_row(depth, index, false);
        }
    }
    pub fn poll_menu(&mut self, tx: &mut Tx) -> bool {
        if let Some((depth, index, due)) = self.popup.as_ref().and_then(|p| p.pending)
            && tx.clock() >= due
        {
            self.menu_row(depth, index, false);
            return true;
        }
        false
    }
    pub fn menu_row(&mut self, depth: usize, index: usize, activate: bool) {
        let Some(p) = &mut self.popup else { return };
        if let Some(action) = p.select(depth, index, activate) {
            let at = p.at;
            self.popup = None;
            self.act(action, at);
        }
    }
    pub fn menu_key(&mut self, key: &Key, tx: &mut Tx) {
        let Some(p) = &mut self.popup else { return };
        p.pending = None;
        tx.cancel_wake(FLYOUT);
        let depth = p.levels.len() - 1;
        let bar = p.bar();
        let level = &mut p.levels[depth];
        let index = level.cursor;
        let branch = index.filter(|&i| matches!(level.items[i].action, Action::Popup(_)));
        tx.instant();
        match (key, depth, bar, branch) {
            (Key::Down | Key::Up | Key::Home | Key::End, ..) => {
                level.navigate(key);
                if let Some(i) = level.cursor {
                    tx.scroll_into_view(row_key(depth, i));
                }
            }
            (Key::Right, _, _, Some(i)) => self.menu_row(depth, i, true),
            (Key::Left | Key::Escape, 1.., ..) => {
                p.levels.pop();
            }
            (Key::Left | Key::Right, 0, Some(current), _) => {
                let count = menus::menu_bar_labels().len();
                let delta = if *key == Key::Left { count - 1 } else { 1 };
                self.switch_bar((current + delta) % count, true);
            }
            (Key::Escape | Key::Left, ..) => self.dismiss(),
            (Key::Text(t), ..) if t != " " => {}
            (Key::Enter | Key::Text(_), ..) => {
                if let Some(i) = index {
                    self.menu_row(depth, i, true);
                    if self.popup.is_none() {
                        tx.blur()
                    }
                }
            }
            _ => {}
        }
    }
}
