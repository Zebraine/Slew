use super::*;
use logisim_editor::{
    RectF, Vec2F,
    drawing::{
        icons::{self, ComponentIcon, Icon},
        thumbnails::{SIZE, Thumbnail},
    },
    plugins,
    scene::DrawOp,
    workspace::library::groups,
};
use std::{cell::RefCell, collections::BTreeMap};
#[derive(Default)]
pub(super) struct Navigation {
    queries: [String; 2],
    toggled: BTreeSet<String>,
    thumbnails: RefCell<BTreeMap<Id, (logisim_core::Circuit, Thumbnail)>>,
}
impl Navigation {
    pub fn query(&self, tab: LayoutTab) -> &str {
        &self.queries[tab as usize]
    }
    pub fn set_query(&mut self, tab: LayoutTab, s: String) {
        self.queries[tab as usize] = s;
        self.toggled.retain(|k| !k.starts_with("search/"))
    }
    pub fn toggle(&mut self, k: String) {
        if !self.toggled.remove(&k) {
            self.toggled.insert(k);
        }
    }
}
fn matches(name: &str, q: &str) -> bool {
    q.is_empty() || name.to_lowercase().contains(q)
}
fn builtin(k: Kind, group: &str, q: &str) -> bool {
    [k.name(), tr(k.name()), group, tr(group)]
        .into_iter()
        .any(|name| matches(name, q))
}
pub(super) enum Symbol {
    Icon(Icon),
    Component(Kind),
    Plugin(usize, usize),
    Circuit(Id),
}
impl Ui<'_> {
    pub(super) fn symbol(&self, symbol: Symbol, on: bool) -> impl IntoElement + use<> {
        let s = self.skin;
        let sz = if matches!(symbol, Symbol::Circuit(_)) {
            SIZE
        } else {
            Vec2F::new(17., 17.)
        };
        let ink = if on { s.a.base } else { s.p.muted };
        let owner = self.owner.clone();
        gpui::canvas(
            |_, _, _| (),
            move |b, _, w, cx| {
                if !w.content_mask().bounds.intersects(&b) {
                    return;
                }
                let Some(owner) = owner.upgrade() else { return };
                let ws = owner.read(cx);
                let m = ws.model.read(cx);
                let sink = &ws.chrome;
                sink.set_scale(w.scale_factor());
                let origin = crate::input::logical(b.origin);
                let r = RectF::from_min_size(origin, sz * s.scale);
                let painter = sink.painter(r, &m.settings);
                match symbol {
                    Symbol::Icon(icon) => icons::paint(&painter, r, icon, ink),
                    Symbol::Component(k) => ComponentIcon::Builtin(k).paint(&painter, r, ink),
                    Symbol::Plugin(i, j) => {
                        if let Some(t) = m.libraries.get(i).and_then(|l| l.manifest.tools.get(j)) {
                            ComponentIcon::Plugin(t).paint(&painter, r, ink)
                        }
                    }
                    Symbol::Circuit(id) => {
                        if let Some(c) = m.editor.session.project.circuit(id) {
                            let mut cache = ws.navigation.thumbnails.borrow_mut();
                            if cache.get(&id).is_none_or(|(old, _)| old != &c.circuit) {
                                cache.insert(id, (c.circuit.clone(), Thumbnail::new(&c.circuit)));
                            }
                            let thumb = &cache[&id].1;
                            let lines = thumb
                                .lines(m.settings.theme)
                                .map(|op| match op {
                                    DrawOp::Line { points, stroke } => DrawOp::Line {
                                        points: points.map(|p| origin + p.to_vec() * s.scale),
                                        stroke,
                                    },
                                    other => other,
                                })
                                .collect::<Vec<_>>();
                            let _ = sink.paint(w, r, &lines);
                            if thumb.missing {
                                icons::paint(
                                    &painter,
                                    RectF::from_center_size(r.center(), Vec2F::new(16., 16.)),
                                    Icon::Chip,
                                    s.p.warning,
                                )
                            }
                        }
                    }
                }
                let _ = sink.paint(w, r, &sink.take());
            },
        )
        .w(s.px(sz.x))
        .h(s.px(sz.y))
        .flex_shrink_0()
    }
    fn group(&self, key: String, name: &str, count: usize, search: bool) -> (ControlDiv, bool) {
        let key = if search { format!("search/{key}") } else { key };
        let expanded = search ^ self.ws.navigation.toggled.contains(&key);
        let row = self
            .button("", Button::Ghost, true, Action::Group(key))
            .w_full()
            .justify_start()
            .child(if expanded { "▾" } else { "▸" })
            .child(label(name).flex_1().font_weight(gpui::FontWeight::SEMIBOLD))
            .child(label(count.to_string()).text_color(color(self.skin.p.muted)));
        (row, expanded)
    }
    pub(super) fn context(&self, b: ControlDiv, menu: Vec<Item>) -> ControlDiv {
        let owner = self.owner.clone();
        b.on_mouse_down(MouseButton::Right, move |e, w, cx| {
            let _ = owner.update(cx, |v, cx| {
                v.act(Action::Popup(menu.clone()), e.position, w, cx)
            });
            cx.stop_propagation()
        })
    }
    fn component_row(&self, name: &str, icon: Symbol, selected: bool, a: Action) -> ControlDiv {
        let b = self
            .toggle("", selected, a.clone())
            .w_full()
            .justify_start()
            .child(self.symbol(icon, selected))
            .child(label(name).flex_1());
        self.context(
            b,
            vec![
                Item::new(name, a),
                Item::new(tr("Select"), Action::Tool(Tool::Select)),
            ],
        )
    }
    pub(super) fn components(&self, q: &str) -> (Div, usize) {
        let mut list = column();
        let mut count = 0;
        for g in groups() {
            let tools = g
                .tools
                .iter()
                .copied()
                .filter(|k| builtin(*k, g.key, q))
                .collect::<Vec<_>>();
            if tools.is_empty() {
                continue;
            }
            count += tools.len();
            let (header, open) = self.group(g.key.into(), tr(g.key), tools.len(), !q.is_empty());
            list = list.child(header);
            if open {
                for k in tools {
                    let t = Tool::Place(k);
                    list = list.child(self.component_row(
                        tr(k.name()),
                        Symbol::Component(k),
                        self.model.editor.tool == t,
                        Action::Tool(t),
                    ))
                }
            }
        }
        for (i, lib) in self.model.libraries.iter().enumerate() {
            let m = &lib.manifest;
            let name = plugins::text(Some(&lib.presentation), &m.name);
            let tools = m
                .tools
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    [
                        &m.name,
                        &m.id,
                        name,
                        &t.name,
                        &t.id,
                        plugins::text(Some(&lib.presentation), &t.name),
                    ]
                    .into_iter()
                    .any(|s| matches(s, q))
                })
                .collect::<Vec<_>>();
            if tools.is_empty() {
                continue;
            }
            count += tools.len();
            let (header, open) = self.group(
                format!("{}/{}", m.id, m.version),
                name,
                tools.len(),
                !q.is_empty(),
            );
            list = list.child(hint(
                header,
                self.skin,
                format!("{} · v{}", m.id, m.version),
            ));
            if open {
                for (j, t) in tools {
                    let selected = self.model.editor.tool == Tool::Place(Kind::Plugin)
                        && self.model.editor.template.plugin.as_ref().is_some_and(|p| {
                            p.plugin == m.id && p.version == m.version && p.tool.id == t.id
                        });
                    let b = self.component_row(
                        plugins::text(Some(&lib.presentation), &t.name),
                        Symbol::Plugin(i, j),
                        selected,
                        Action::Plugin(i, j),
                    );
                    list = list.child(hint(
                        b,
                        self.skin,
                        tf!("{} · {} ports", name, t.ports.len()),
                    ))
                }
            }
        }
        (list, count)
    }
    pub(super) fn circuits(&self, q: &str) -> (Div, usize) {
        let p = &self.model.editor.session.project;
        let mut list = column();
        let mut count = 0;
        let mut groups = vec![Vec::new(); self.ws.libraries.len() + 1];
        for d in &p.circuits {
            let group = self
                .ws
                .libraries
                .iter()
                .position(|g| g.circuits.contains(&d.id));
            if matches(&d.name, q) || group.is_some_and(|i| matches(&self.ws.libraries[i].name, q))
            {
                groups[group.map_or(0, |i| i + 1)].push(d);
                count += 1
            }
        }
        for (i, defs) in groups.into_iter().enumerate() {
            if defs.is_empty() {
                continue;
            }
            if i != 0 {
                let lib = &self.ws.libraries[i - 1];
                let (header, open) =
                    self.group(format!("lib/{i}"), &lib.name, defs.len(), !q.is_empty());
                list = list.child(header);
                if !open {
                    continue;
                }
            }
            for d in defs {
                let id = d.id;
                let active = self.ws.context.active == id;
                let can_place = p.can_instantiate(self.ws.context.active, id);
                let owner = self.owner.clone();
                let s = self.skin;
                let mut b = row()
                    .id(("circuit", id))
                    .w_full()
                    .flex_shrink_0()
                    .h(s.px(SIZE.y + 4.))
                    .gap(s.gap())
                    .px(s.gap())
                    .rounded(s.px(5.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(color(s.a.soft)))
                    .child(self.symbol(Symbol::Circuit(id), active))
                    .child(label(&d.name).flex_1());
                if active {
                    b = b.bg(color(s.a.selected)).text_color(color(s.a.base))
                }
                if p.main == id {
                    b = b.child(label(tr("Main circuit")).text_size(s.px(11.)))
                } else if can_place {
                    b = b.child("◇")
                }
                b = b.on_click(move |e, w, cx| {
                    let _ = owner.update(cx, |v, cx| {
                        if e.click_count() >= 2 {
                            v.act(Action::Open(id, false), e.position(), w, cx)
                        } else if can_place {
                            v.act(
                                Action::Tool(Tool::Place(Kind::Subcircuit(id))),
                                e.position(),
                                w,
                                cx,
                            )
                        }
                    });
                });
                let tip = tr(if can_place {
                    "Double-click to edit; single-click another circuit to place an instance."
                } else {
                    "Double-click to edit this circuit."
                });
                list = list.child(hint(
                    self.context(b, self.project_menu(id, true)),
                    s,
                    tip.into(),
                ))
            }
        }
        (list, count)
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
        i18n::with_language(logisim_editor::Language::SimplifiedChinese, || {
            let q = tr("Wiring");
            assert_ne!(q, "Wiring");
            assert!(builtin(Kind::Pin, "Wiring", q));
            assert!(!builtin(Kind::Text, "Base", q));
            assert!(builtin(Kind::Pin, "Wiring", "pin"))
        })
    }
}
