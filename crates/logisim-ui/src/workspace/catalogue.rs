use super::*;
use logisim_editor::{
    RectF, Rgba8, Vec2F,
    drawing::{
        icons::{self, ComponentIcon, Icon},
        thumbnails::{SIZE, Thumbnail},
    },
    plugins,
    scene::{CanvasSink, DrawOp},
    workspace::library::groups,
};
use std::{cell::RefCell, sync::Arc};
#[derive(Default)]
pub(super) struct Navigation {
    queries: [String; 2],
    toggled: BTreeSet<String>,
    symbols: RefCell<crate::raster::Cache<Key, Arc<gpui::RenderImage>, 256, { 8 * 1024 * 1024 }>>,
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
#[derive(Clone, Hash, PartialEq, Eq)]
enum Source {
    Circuit(Id, u64),
    Icon(Icon),
    Builtin(&'static str),
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    source: Source,
    theme: u8,
    ink: [u8; 4],
    dimensions: [u32; 2],
    scale: u32,
}

#[derive(Clone, Copy)]
pub(super) enum Symbol {
    Icon(Icon),
    Component(Kind),
    Plugin(usize, usize),
    Circuit(Id),
}
impl Navigation {
    fn image(
        &self,
        m: &CanvasModel,
        sink: &GpuiCanvasSink,
        symbol: Symbol,
        ink: Rgba8,
        size: Vec2F,
    ) -> Result<Arc<gpui::RenderImage>, String> {
        let scale = sink.scale();
        let pixels = size * scale;
        let dimensions = [pixels.x.ceil() as u32, pixels.y.ceil() as u32];
        let source = match symbol {
            Symbol::Circuit(id) => Source::Circuit(id, m.editor.session.revision()),
            Symbol::Icon(icon) => Source::Icon(icon),
            Symbol::Component(k) => Source::Builtin(k.name()),
            Symbol::Plugin(..) => unreachable!("plugin packages are dynamic"),
        };
        let key = Key {
            source,
            theme: m.settings.theme as u8,
            ink: if matches!(symbol, Symbol::Circuit(_)) {
                [0; 4]
            } else {
                [ink.r, ink.g, ink.b, ink.a]
            },
            dimensions,
            scale: scale.to_bits(),
        };
        if let Some(image) = self.symbols.borrow_mut().get(&key) {
            return Ok(Arc::clone(&image));
        }
        let r = RectF::from_min_size(logisim_editor::PointF::default(), size);
        let painter = sink.painter(r, &m.settings);
        match symbol {
            Symbol::Circuit(id) => {
                let c = m
                    .editor
                    .session
                    .project
                    .circuit(id)
                    .ok_or("Missing circuit")?;
                let thumb = Thumbnail::new(&c.circuit);
                for op in thumb.lines(m.settings.theme) {
                    if let DrawOp::Line { points, stroke } = op {
                        sink.emit(DrawOp::Line {
                            points: points.map(|p| (p.to_vec() * (size.x / SIZE.x)).to_point()),
                            stroke,
                        });
                    }
                }
                if thumb.missing {
                    icons::paint(
                        &painter,
                        RectF::from_center_size(r.center(), Vec2F::splat(16.)),
                        Icon::Chip,
                        m.settings.theme.palette().warning,
                    );
                }
            }
            Symbol::Icon(icon) => icons::paint(&painter, r, icon, ink),
            Symbol::Component(k) => ComponentIcon::Builtin(k).paint(&painter, r, ink),
            Symbol::Plugin(..) => unreachable!(),
        }
        let map = export::render(sink, r, &sink.take())?;
        let image = crate::raster::texture(&map);
        self.symbols
            .borrow_mut()
            .insert(key, image.clone(), map.data().len());
        Ok(image)
    }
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
                if let Symbol::Plugin(i, j) = symbol {
                    let r = RectF::from_min_size(crate::input::logical(b.origin), sz * s.scale);
                    if let Some(t) = m.libraries.get(i).and_then(|l| l.manifest.tools.get(j)) {
                        ComponentIcon::Plugin(t).paint(&sink.painter(r, &m.settings), r, ink);
                        let _ = sink.paint(w, r, &sink.take());
                    }
                    return;
                }
                match ws.navigation.image(m, sink, symbol, ink, sz * s.scale) {
                    Ok(image) => {
                        let _ = w.paint_image(b, b, Default::default(), image, 0, false);
                    }
                    Err(e) => eprintln!("Catalogue paint failed: {e}"),
                }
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
        let mut groups = vec![Vec::new(); self.model.groups.len() + 1];
        for d in &p.circuits {
            let group = self
                .model
                .groups
                .iter()
                .position(|g| g.circuits.contains(&d.id));
            if matches(&d.name, q) || group.is_some_and(|i| matches(&self.model.groups[i].name, q))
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
                let lib = &self.model.groups[i - 1];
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
                    .rounded(s.small())
                    .cursor_pointer()
                    .hover(move |d| d.bg(color(s.a.soft)))
                    .child(self.symbol(Symbol::Circuit(id), active))
                    .child(label(&d.name).flex_1());
                if active {
                    b = b.bg(color(s.a.selected)).text_color(color(s.a.selected_fg))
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

    #[test]
    fn thumbnails_reuse_pixels_until_revision_theme_or_physical_size_changes() {
        use logisim_core::Point;
        let mut m = CanvasModel::default();
        let id = m.editor.session.context.active;
        let sink = GpuiCanvasSink::new(1.);
        let nav = Navigation::default();
        let image = |m: &CanvasModel, size| {
            nav.image(m, &sink, Symbol::Circuit(id), Rgba8::WHITE, size)
                .unwrap()
        };
        let blank = image(&m, SIZE);
        assert!(blank.as_bytes(0).unwrap().iter().all(|&b| b == 0));
        m.editor
            .session
            .circuit
            .add_wire(Point::ZERO, Point::new(100, 0));
        m.editor.sync_project();
        let first = image(&m, SIZE);
        assert!(!Arc::ptr_eq(&blank, &first));
        assert!(
            first
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 0)
        );
        m.editor.simulation.view.ticks += 1;
        assert!(Arc::ptr_eq(&first, &image(&m, SIZE)));
        m.settings.theme = logisim_editor::ThemeMode::Dark;
        let dark = image(&m, SIZE);
        assert_ne!(dark.as_bytes(0), first.as_bytes(0));
        sink.set_scale(1.25);
        let scaled = image(&m, SIZE);
        assert_eq!(scaled.as_bytes(0).unwrap().len(), 70 * 48 * 4);
        assert!(Arc::ptr_eq(&scaled, &image(&m, SIZE)));
        assert!(!Arc::ptr_eq(&scaled, &image(&m, SIZE * 1.5)));
        m.replace_project(Project::default());
        assert!(!Arc::ptr_eq(&scaled, &image(&m, SIZE)));
    }
}
