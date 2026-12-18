use super::*;
use crate::raster::{Cache, ImageDrops, Texture};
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
    pub(super) focused: Option<usize>,
    pub(super) error: Option<String>,
    rows: RefCell<Vec<Action>>,
    scroll: [gpui::ScrollHandle; 4],
    reveal: Cell<Option<Id>>,
    toggled: BTreeSet<String>,
    symbols: RefCell<Cache<Key, Texture, 256, { 8 * 1024 * 1024 }>>,
    drops: ImageDrops,
}
impl Navigation {
    pub(super) fn clear_project_caches(&mut self, w: &mut Window) {
        self.symbols.get_mut().clear();
        self.drops.flush(w);
        *self = Self::default();
    }

    pub fn query(&self, tab: LayoutTab) -> &str {
        &self.queries[tab as usize]
    }
    pub fn set_query(&mut self, tab: LayoutTab, s: String) {
        if self.query(tab) == s {
            return;
        }
        self.focused = None;
        self.queries[tab as usize] = s;
        if !self.query(tab).is_empty() {
            self.scroll(tab).set_offset(Default::default())
        }
        self.toggled.retain(|k| !k.starts_with("search/"))
    }
    pub(super) fn scroll(&self, tab: LayoutTab) -> &gpui::ScrollHandle {
        &self.scroll[tab as usize + if self.query(tab).is_empty() { 0 } else { 2 }]
    }
    pub(super) fn reveal(&mut self, m: &CanvasModel) {
        self.focused = None;
        let active = m.editor.session.context.active;
        if let Some(lib) = m.groups.iter().find(|g| g.circuits.contains(&active)) {
            self.toggled.insert(format!("lib/{}", lib.circuits[0]));
        }
        self.reveal.set(Some(active));
    }
    pub(super) fn begin(&self) {
        self.rows.borrow_mut().clear()
    }
    fn add(&self, a: Action) -> usize {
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
    theme: logisim_editor::ResolvedTheme,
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
            theme: sink.theme(&m.display_settings()),
            ink: if matches!(symbol, Symbol::Circuit(_)) {
                [0; 4]
            } else {
                [ink.r, ink.g, ink.b, ink.a]
            },
            dimensions,
            scale: scale.to_bits(),
        };
        if let Some(image) = self.symbols.borrow_mut().get(&key) {
            return Ok(image.image.clone());
        }
        let r = RectF::from_min_size(logisim_editor::PointF::default(), size);
        let painter = sink.painter(r, &m.display_settings());
        match symbol {
            Symbol::Circuit(id) => {
                let c = m
                    .editor
                    .session
                    .project
                    .circuit(id)
                    .ok_or("Missing circuit")?;
                let thumb = Thumbnail::new(&c.circuit);
                for op in thumb.lines(key.theme.palette) {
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
                        key.theme.palette.warning,
                    );
                }
            }
            Symbol::Icon(icon) => icons::paint(&painter, r, icon, ink),
            Symbol::Component(k) => ComponentIcon::Builtin(k).paint(&painter, r, ink),
            Symbol::Plugin(..) => unreachable!(),
        }
        let map = export::render(sink, r, &sink.take())?;
        let texture = crate::raster::texture(&map, &self.drops);
        let cached = self
            .symbols
            .borrow_mut()
            .insert(key, texture, map.data().len());
        Ok(cached.image.clone())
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
                        ComponentIcon::Plugin(t).paint(
                            &sink.painter(r, &m.display_settings()),
                            r,
                            ink,
                        );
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
                ws.navigation.drops.flush(w);
                sink.flush_images(w);
            },
        )
        .w(s.px(sz.x))
        .h(s.px(sz.y))
        .flex_shrink_0()
    }
    fn group(&self, key: String, name: &str, count: usize, search: bool) -> (ControlDiv, bool) {
        let key = if search { format!("search/{key}") } else { key };
        let expanded = search ^ self.ws.navigation.toggled.contains(&key);
        let n = self.ws.navigation.add(Action::Group(key.clone()));
        let row = self
            .button("", Button::Ghost, true, Action::Group(key))
            .when(self.ws.navigation.focused == Some(n), |b| {
                b.shadow(self.skin.ring())
            })
            .w_full()
            .justify_start()
            .child(label(if expanded { "▾" } else { "▸" }).w(self.skin.px(14.)))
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
        let n = self.ws.navigation.add(a.clone());
        let b = self
            .toggle("", selected, a.clone())
            .pl(self.skin.px(12.))
            .border_l_1()
            .border_color(color(self.skin.p.hairline))
            .when(self.ws.navigation.focused == Some(n), |b| {
                b.shadow(self.skin.ring())
            })
            .when(selected, |b| b.child("⊕"))
            .w_full()
            .justify_start()
            .child(self.symbol(icon, selected))
            .child(label(name).flex_1());
        self.context(
            self.drag_source(b, icon, n, true),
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
                let (header, open) = self.group(
                    format!("lib/{}", lib.circuits[0]),
                    &lib.name,
                    defs.len(),
                    !q.is_empty(),
                );
                list = list.child(header);
                if !open {
                    continue;
                }
            }
            for d in defs {
                let id = d.id;
                let n = self.ws.navigation.add(Action::Open(id, false));
                if self.ws.navigation.reveal.get() == Some(id) {
                    self.ws
                        .navigation
                        .scroll(LayoutTab::Circuits)
                        .scroll_to_item(n);
                    self.ws.navigation.reveal.set(None);
                }
                if matches!(self.ws.edit,Some((Field::Rename(target),_)) if target==id) {
                    list = list.child(
                        column()
                            .flex_shrink_0()
                            .py(self.skin.px(7.))
                            .debug_selector(|| "rename-row".into())
                            .child(row().child(self.text_field(
                                Field::Rename(id),
                                d.name.clone(),
                                256,
                                false,
                                "",
                            )))
                            .when_some(self.ws.navigation.error.as_ref(), |r, e| {
                                r.child(label(tr(e)).text_color(color(self.skin.p.danger)))
                            }),
                    );
                    continue;
                }
                let active = self.ws.context.active == id;
                let can_place = p.can_instantiate(self.ws.context.active, id);
                let owner = self.owner.clone();
                let s = self.skin;
                let mut b = row()
                    .id(("circuit", id))
                    .when(self.ws.navigation.focused == Some(n), |b| {
                        b.shadow(s.ring())
                    })
                    .w_full()
                    .flex_shrink_0()
                    .h(s.px(SIZE.y + 4.))
                    .gap(s.gap())
                    .px(s.gap())
                    .when(i != 0, |b| {
                        b.pl(s.px(12.))
                            .border_l_1()
                            .border_color(color(s.p.hairline))
                    })
                    .rounded(s.small())
                    .cursor_pointer()
                    .hover(move |d| d.bg(color(s.a.soft)))
                    .child(self.symbol(Symbol::Circuit(id), active))
                    .child(label(&d.name).flex_1());
                if active {
                    b = b
                        .border_l_2()
                        .border_color(color(s.a.base))
                        .text_color(color(s.a.selected_fg))
                }
                if p.main == id {
                    b = b.child(label(tr("Main circuit")).text_size(s.px(11.)))
                }
                if can_place {
                    let t = Tool::Place(Kind::Subcircuit(id));
                    b = b.child(self.toggle("⊕", self.model.editor.tool == t, Action::Tool(t)));
                }
                b = self
                    .drag_source(b, Symbol::Circuit(id), n, can_place)
                    .on_click(move |e, w, cx| {
                        if e.click_count() >= 2 {
                            let _ = owner.update(cx, |v, cx| {
                                v.act(Action::Open(id, false), e.position(), w, cx)
                            });
                        }
                    });
                let tip = tr(if can_place {
                    "Double-click to open. Drag or use ⊕ to place."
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

pub(super) struct Placement {
    symbol: Symbol,
    start: Point<Pixels>,
    at: Option<Point<Pixels>>,
}
impl Placement {
    pub(super) fn motion(&mut self, at: Point<Pixels>) {
        let delta = at - self.start;
        if self.at.is_some() || f32::from(delta.x).hypot(delta.y.into()) >= 5. {
            self.at = Some(at)
        }
    }
    fn snapped(m: &CanvasModel, view: Viewport, at: Point<Pixels>) -> Option<logisim_core::Point> {
        let p = crate::input::logical(at);
        let world = view.world(p);
        view.rect
            .contains(p)
            .then(|| m.editor.snap(world, 7. / view.camera.zoom))
    }
}
impl Ui<'_> {
    fn drag_source(
        &self,
        b: ControlDiv,
        symbol: Symbol,
        index: usize,
        enabled: bool,
    ) -> ControlDiv {
        let owner = self.owner.clone();
        b.on_mouse_down(MouseButton::Left, move |e, w, cx| {
            let _ = owner.update(cx, |v, cx| {
                v.navigation.focused = Some(index);
                w.focus(&v.focus, cx);
                if enabled && !v.context.appearance_mode {
                    v.catalogue_drag = Some(Placement {
                        symbol,
                        start: e.position,
                        at: None,
                    });
                }
                cx.notify()
            });
        })
    }
    pub(super) fn catalogue_ghost(&self) -> Option<Div> {
        let d = self.ws.catalogue_drag.as_ref()?;
        let at = d.at?;
        let s = self.skin;
        let snap = Placement::snapped(self.model, self.viewport, at);
        let pt = snap
            .map(|p| self.viewport.screen(p))
            .unwrap_or_else(|| crate::input::logical(at));
        let viewport = self.viewport;
        let owner = self.owner.clone();
        let symbol = d.symbol;
        let overlay = gpui::canvas(
            |_, _, _| (),
            move |_, _, w, cx| {
                let Some(at) = snap else { return };
                let Some(owner) = owner.upgrade() else { return };
                let ws = owner.read(cx);
                let m = ws.model.read(cx);
                let mut preview = match symbol {
                    Symbol::Circuit(id) => m.editor.placement_preview(Kind::Subcircuit(id)),
                    Symbol::Component(k) => m.editor.placement_preview(k),
                    Symbol::Plugin(i, j) => {
                        let Some(plugin) = m
                            .libraries
                            .get(i)
                            .and_then(|l| l.manifest.components().into_iter().nth(j))
                        else {
                            return;
                        };
                        logisim_core::Component::from_plugin(plugin, at)
                    }
                    _ => return,
                };
                preview.position = at;
                let sink = &ws.chrome;
                let painter = sink.painter(viewport.rect, &m.display_settings());
                logisim_editor::drawing::component(
                    &painter, &viewport, &preview, false, true, None, None,
                );
                let _ = sink.paint(w, viewport.rect, &sink.take());
            },
        )
        .absolute()
        .size_full();
        Some(
            div().absolute().inset_0().child(overlay).child(
                row()
                    .absolute()
                    .left(px(pt.x) - s.px(8.))
                    .top(px(pt.y) - s.px(9.))
                    .rounded(s.small())
                    .bg(color(s.p.elevated))
                    .border_1()
                    .border_color(color(if snap.is_some() { s.a.base } else { s.p.danger }))
                    .opacity(0.85)
                    .child(if snap.is_some() { "⊕" } else { "×" })
                    .child(self.symbol(d.symbol, true)),
            ),
        )
    }
}
impl GpuiWorkspace {
    pub(super) fn drop_catalogue(
        &mut self,
        at: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.catalogue_drag.take() else {
            return;
        };
        cx.notify();
        if self.busy() || d.at.is_none() || self.context.appearance_mode {
            return;
        }
        let Some(p) = Placement::snapped(self.model.read(cx), self.viewport(cx), at) else {
            return;
        };
        self.model.update(cx, |m, cx| {
            match d.symbol {
                Symbol::Component(k) => m.editor.set_tool(Tool::Place(k)),
                Symbol::Circuit(id)
                    if m.editor
                        .session
                        .project
                        .can_instantiate(m.editor.session.context.active, id) =>
                {
                    m.editor.set_tool(Tool::Place(Kind::Subcircuit(id)))
                }
                Symbol::Plugin(l, i) => {
                    if let Some(c) = m
                        .libraries
                        .get(l)
                        .and_then(|lib| lib.manifest.components().into_iter().nth(i))
                    {
                        m.editor.set_plugin_tool(c)
                    } else {
                        return;
                    }
                }
                _ => return,
            }
            m.editor.place(p);
            m.editor.sync_after_frame();
            m.refresh_focus();
            cx.notify()
        });
        self.navigation.focused = None;
        self.focus_canvas(w, cx)
    }
    pub(super) fn rename(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        let m = self.model.read(cx);
        let Some(def) = m.editor.session.project.circuit(id) else {
            return;
        };
        let name = def.name.clone();
        self.layout.tab = LayoutTab::Circuits;
        if !matches(
            &name,
            &self.navigation.query(self.layout.tab).to_lowercase(),
        ) {
            self.navigation.set_query(self.layout.tab, String::new());
        }
        if let Some(lib) = m.groups.iter().find(|g| g.circuits.contains(&id)) {
            let k = format!("lib/{}", lib.circuits[0]);
            self.navigation.toggled.remove(&format!("search/{k}"));
            self.navigation.toggled.insert(k);
        }
        self.navigation.reveal.set(Some(id));
        self.navigation.error = None;
        self.start_text(Field::Rename(id), name, 256, false, w, cx)
    }
    pub(super) fn catalogue_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "escape" && self.catalogue_drag.take().is_some() {
            cx.notify();
            return true;
        }
        let tab = self.layout.tab;
        if matches!(self.edit,Some((Field::Search(_),ref d)) if !d.composing())
            && matches!(key, "down" | "enter")
        {
            let Some(idx) = self
                .navigation
                .rows
                .borrow()
                .iter()
                .position(|a| !matches!(a, Action::Group(_)))
            else {
                return false;
            };
            self.finish_text(Edit::Commit, w, cx);
            self.navigation.focused = Some(idx);
            self.navigation.scroll(tab).scroll_to_item(idx);
            w.focus(&self.focus, cx);
            if key == "down" {
                return true;
            }
        }
        if self.edit.is_some() || self.model.read(cx).editor.simulation.typing() {
            return false;
        }
        let focused = self.navigation.focused.filter(|_| self.focus.is_focused(w));
        let current = focused.and_then(|n| self.navigation.rows.borrow().get(n).cloned());
        if key == "f2" && focused.is_none() {
            let scope = if self.context.appearance_mode {
                logisim_preferences::shortcuts::Scope::Appearance
            } else {
                logisim_preferences::shortcuts::Scope::Canvas
            };
            if self
                .settings(cx)
                .shortcuts
                .command(
                    logisim_editor::shortcuts::Chord::from_key("F2", false, false, false, false),
                    scope,
                    cx.platform_info().is_mac(),
                )
                .is_some()
            {
                return false;
            }
        }
        if key == "f2" && tab == LayoutTab::Circuits {
            if let Some(Action::Open(id, _)) = current {
                self.rename(id, w, cx)
            } else if current.is_none() {
                self.rename(self.context.active, w, cx)
            }
            return true;
        }
        let Some(n) = focused else { return false };
        let len = self.navigation.rows.borrow().len();
        let idx = match (key, current) {
            ("down", _) => (n + 1).min(len.saturating_sub(1)),
            ("up", _) => n.saturating_sub(1),
            ("escape", _) => {
                self.navigation.focused = None;
                self.focus_canvas(w, cx);
                cx.notify();
                return true;
            }
            ("delete", Some(Action::Open(id, _))) => {
                self.act(
                    Action::Project(id, CircuitCommand::Remove),
                    Default::default(),
                    w,
                    cx,
                );
                return true;
            }
            ("enter" | "space", Some(Action::Group(k))) => {
                self.navigation.toggle(k);
                n
            }
            ("enter" | "space", Some(action)) => {
                self.act(action, Default::default(), w, cx);
                return true;
            }
            ("left" | "right", Some(Action::Group(k))) => {
                let expanded = k.starts_with("search/") ^ self.navigation.toggled.contains(&k);
                if expanded != (key == "right") {
                    self.navigation.toggle(k)
                }
                n
            }
            ("left", _) => self
                .navigation
                .rows
                .borrow()
                .iter()
                .take(n)
                .enumerate()
                .filter(|(_, r)| matches!(r, Action::Group(_)))
                .map(|(i, _)| i)
                .next_back()
                .unwrap_or(n),
            _ => return false,
        };
        self.navigation.focused = Some(idx);
        self.navigation.scroll(tab).scroll_to_item(idx);
        cx.notify();
        true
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
        let mut nav = Navigation::default();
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
        m.settings.color_scheme = logisim_editor::ColorScheme::Nord;
        let nord = image(&m, SIZE);
        assert_ne!(nord.as_bytes(0), dark.as_bytes(0));
        m.settings.colors_mut().border = Some([255, 0, 0]);
        assert_ne!(nord.as_bytes(0), image(&m, SIZE).as_bytes(0));
        sink.set_scale(1.25);
        let scaled = image(&m, SIZE);
        assert_eq!(scaled.as_bytes(0).unwrap().len(), 70 * 48 * 4);
        assert!(Arc::ptr_eq(&scaled, &image(&m, SIZE)));
        assert!(!Arc::ptr_eq(&scaled, &image(&m, SIZE * 1.5)));
        m.replace_project(Project::default());
        assert!(!Arc::ptr_eq(&scaled, &image(&m, SIZE)));
        let mut app = gpui::TestAppContext::single();
        assert!(Arc::strong_count(&scaled) > 1);
        app.add_empty_window()
            .update(|w, _| nav.clear_project_caches(w));
        assert_eq!(Arc::strong_count(&scaled), 1);
    }
}
