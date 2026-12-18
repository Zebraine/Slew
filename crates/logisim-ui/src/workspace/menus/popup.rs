//! Trigger and row geometry is in window pixels throughout. Each level keeps
//! its own scroll position, including while a deeper level owns the keyboard.
use super::*;
use gpui::{Bounds, Size, point, size};
use std::{cell::RefCell, collections::BTreeMap, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Trigger {
    Bar(usize),
    Tools,
    Simulation,
    Status,
    Rate,
    Project,
    Swatch(usize),
    Category,
    Property(usize),
    Setting(usize),
}
#[derive(Default)]
pub(in crate::workspace) struct Anchors {
    bounds: RefCell<BTreeMap<Trigger, Bounds<Pixels>>>,
}

struct Level {
    items: Vec<Item>,
    cursor: Option<usize>,
    scroll: gpui::ScrollHandle,
}
impl Level {
    fn new(items: Vec<Item>) -> Self {
        let mut level = Self {
            items,
            cursor: None,
            scroll: gpui::ScrollHandle::new(),
        };
        let checked = level.items.iter().position(|i| i.checked && i.enabled);
        if let Some(i) = checked {
            level.highlight(i)
        } else {
            level.navigate("home")
        }
        level
    }
    fn highlight(&mut self, n: usize) {
        self.cursor = Some(n);
        self.scroll.scroll_to_item(n)
    }
    fn navigate(&mut self, key: &str) {
        let n = self.items.len();
        let backward = matches!(key, "up" | "end");
        let start = match (key, self.cursor) {
            ("down", Some(i)) => i + 1,
            ("up", Some(i)) => i + n - 1,
            _ if backward => n.saturating_sub(1),
            _ => 0,
        };
        for j in 0..n {
            let i = if backward { start + n - j } else { start + j } % n;
            if self.items[i].enabled {
                self.highlight(i);
                break;
            }
        }
    }
}
enum Navigation {
    Stay,
    Close,
    Root(usize),
    Run(Action),
}
pub(in crate::workspace) struct Popup {
    trigger: Option<Trigger>,
    origin: Point<Pixels>,
    restore: Option<FocusHandle>,
    levels: Vec<Level>,
    last: Option<Point<Pixels>>,
    pending: Option<((usize, usize), gpui::Task<()>)>,
}
impl Popup {
    pub(in crate::workspace) fn anchored(&self) -> bool {
        self.trigger.is_some()
    }
    fn new(
        trigger: Option<Trigger>,
        origin: Point<Pixels>,
        items: Vec<Item>,
        restore: Option<FocusHandle>,
    ) -> Self {
        Self {
            trigger,
            origin,
            restore,
            levels: vec![Level::new(items)],
            last: None,
            pending: None,
        }
    }
    fn root_bounds(&self, anchors: &Anchors) -> Option<Bounds<Pixels>> {
        match self.trigger {
            Some(id) => anchors.bounds.borrow().get(&id).copied(),
            None => Some(Bounds::new(self.origin, Size::default())),
        }
    }
    fn switch_bar(&mut self, i: usize, items: Vec<Item>) {
        *self = Self::new(
            Some(Trigger::Bar(i)),
            self.origin,
            items,
            self.restore.take(),
        );
    }
    fn bar(&self) -> Option<usize> {
        if let Some(Trigger::Bar(i)) = self.trigger {
            Some(i)
        } else {
            None
        }
    }
    fn scrubs_to(&self, i: usize) -> bool {
        self.bar().is_some_and(|active| active != i)
    }
    fn select(&mut self, depth: usize, n: usize, run: bool) -> Navigation {
        self.pending = None;
        self.levels.truncate(depth + 1);
        let level = &mut self.levels[depth];
        if !level.items[n].enabled {
            level.cursor = None;
            return Navigation::Stay;
        }
        level.cursor = Some(n);
        match &level.items[n].action {
            Action::Popup(child) => {
                let level = Level::new(child.clone());
                self.levels.push(level)
            }
            action if run => return Navigation::Run(action.clone()),
            _ => {}
        }
        Navigation::Stay
    }
    fn key(&mut self, key: &str) -> Navigation {
        self.pending = None;
        self.last = None;
        let depth = self.levels.len() - 1;
        let bar = self.bar();
        let level = &mut self.levels[depth];
        match key {
            "escape" | "left" if depth > 0 => {
                self.levels.pop();
            }
            "escape" => return Navigation::Close,
            "up" | "down" | "home" | "end" => level.navigate(key),
            "right" | "enter" | "space"
                if level.cursor.is_some_and(|n| {
                    key != "right" || matches!(level.items[n].action, Action::Popup(_))
                }) =>
            {
                let n = level.cursor.unwrap();
                return self.select(depth, n, true);
            }
            "left" | "right" if bar.is_some() => {
                return Navigation::Root((bar.unwrap() + if key == "right" { 1 } else { 6 }) % 7);
            }
            _ => {}
        }
        Navigation::Stay
    }
}

impl GpuiWorkspace {
    pub(crate) fn is_open(&self, id: Trigger) -> bool {
        self.popup.as_ref().is_some_and(|p| p.trigger == Some(id))
    }
    pub(super) fn dismiss_bar_outside(
        &mut self,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.popup.as_ref().and_then(Popup::bar).is_some()
            && !self
                .anchors
                .bounds
                .borrow()
                .iter()
                .any(|(id, b)| matches!(id, Trigger::Bar(_)) && b.contains(&position))
        {
            self.dismiss_popup(w, cx);
            cx.stop_propagation();
        }
    }
    pub(super) fn scrubs_to(&self, i: usize) -> bool {
        self.popup.as_ref().is_some_and(|p| p.scrubs_to(i))
    }
    pub(super) fn switch_bar(&mut self, i: usize, cx: &mut Context<Self>) {
        let items = self.items_for(Trigger::Bar(i), cx);
        if let Some(p) = &mut self.popup {
            p.switch_bar(i, items);
            cx.notify()
        }
    }
    pub(in crate::workspace) fn focus_menu_bar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_popup(Some(Trigger::Bar(0)), Default::default(), Vec::new(), w, cx)
    }
    fn items_for(&self, trigger: Trigger, cx: &Context<Self>) -> Vec<Item> {
        let ui = Ui::new(self, cx.weak_entity(), cx, Default::default());
        i18n::with_language(ui.model.settings.language, || ui.menu_items(trigger))
    }
    pub(in crate::workspace) fn open_popup(
        &mut self,
        id: Option<Trigger>,
        at: Point<Pixels>,
        items: Vec<Item>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id.is_some_and(|i| self.is_open(i)) {
            self.dismiss_popup(w, cx);
            return;
        }
        let restore = self
            .popup
            .take()
            .and_then(|p| p.restore)
            .or_else(|| w.focused(cx));
        let items = match id {
            Some(
                trigger @ (Trigger::Bar(_) | Trigger::Simulation | Trigger::Rate | Trigger::Status),
            ) => self.items_for(trigger, cx),
            _ => items,
        };
        self.popup = Some(Popup::new(id, at, items, restore));
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(in crate::workspace) fn dismiss_popup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.popup.take() {
            if let Some(handle) = p.restore {
                w.focus(&handle, cx)
            } else if !self.busy() {
                self.focus_canvas(w, cx)
            }
            cx.notify()
        }
    }
    fn navigate(&mut self, nav: Navigation, w: &mut Window, cx: &mut Context<Self>) {
        match nav {
            Navigation::Stay => cx.notify(),
            Navigation::Root(i) => self.switch_bar(i, cx),
            Navigation::Close => self.dismiss_popup(w, cx),
            Navigation::Run(a) => {
                self.dismiss_popup(w, cx);
                self.act(a, Default::default(), w, cx)
            }
        }
    }
    pub(in crate::workspace) fn popup_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.popup {
            let nav = p.key(key);
            self.navigate(nav, w, cx)
        }
    }
    pub(in crate::workspace) fn activate_row(
        &mut self,
        depth: usize,
        n: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.popup
            && p.levels.get(depth).is_some_and(|l| n < l.items.len())
        {
            let nav = p.select(depth, n, true);
            self.navigate(nav, w, cx)
        }
    }
    fn hover_row(&mut self, depth: usize, n: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let reduced = self.settings(cx).reduce_motion;
        let Some(p) = &mut self.popup else { return };
        let Some(l) = p.levels.get(depth) else { return };
        let last = p.last.replace(at);
        if p.pending.as_ref().is_some_and(|(id, _)| *id == (depth, n)) {
            return;
        }
        p.pending = None;
        let child = p.levels.get(depth + 1);
        let submenu = matches!(l.items[n].action, Action::Popup(_));
        if l.cursor == Some(n) && (!submenu || child.is_some()) {
            return;
        }
        let crossing =
            child.is_some_and(|c| last.is_some_and(|prev| toward(prev, at, c.scroll.bounds())));
        if !crossing || reduced {
            if !submenu || reduced {
                p.select(depth, n, false);
                cx.notify();
                return;
            }
            p.levels.truncate(depth + 1);
            p.levels[depth].cursor = Some(n);
            cx.notify()
        }
        let wait = cx
            .background_executor()
            .timer(Duration::from_millis(if crossing { 260 } else { 150 }));
        p.pending = Some((
            (depth, n),
            cx.spawn(async move |weak, cx| {
                wait.await;
                let _ = weak.update(cx, |v, cx| {
                    if let Some(p) = &mut v.popup
                        && p.pending.as_ref().is_some_and(|(id, _)| *id == (depth, n))
                    {
                        p.select(depth, n, false);
                        cx.notify()
                    }
                });
            }),
        ));
    }
}

// Allow the pointer to cross sibling rows inside the triangle between the
// last pointer sample and the near edge of a right- or left-opening child.
fn toward(prev: Point<Pixels>, at: Point<Pixels>, child: Bounds<Pixels>) -> bool {
    let edge = if prev.x < child.left() {
        child.left()
    } else {
        child.right()
    };
    if edge == prev.x {
        return false;
    }
    let t = (at.x - prev.x) / (edge - prev.x);
    t > 0.
        && t <= 1.
        && at.y >= prev.y + (child.top() - px(8.) - prev.y) * t
        && at.y <= prev.y + (child.bottom() + px(8.) - prev.y) * t
}

#[derive(Clone, Copy)]
enum Anchor {
    Bar,
    Field,
    Child,
    Point,
}
fn place(
    anchor: Anchor,
    b: Bounds<Pixels>,
    ideal: Size<Pixels>,
    screen: Size<Pixels>,
    margin: Pixels,
) -> Bounds<Pixels> {
    let right = screen.width - margin;
    let bottom = screen.height - margin;
    let width = ideal.width.min(right - margin).max(px(1.));
    let mut height = ideal.height.min(bottom - margin).max(px(1.));
    let mut x = b.left();
    let mut y = b.top();
    match anchor {
        Anchor::Bar => {
            y = b.bottom();
            height = height.min((bottom - y).max(px(1.)))
        }
        Anchor::Field => {
            let above = b.top() - margin;
            let below = bottom - b.bottom();
            if height > below && above > below {
                height = height.min(above).max(px(1.));
                y = b.top() - height
            } else {
                height = height.min(below).max(px(1.));
                y = b.bottom()
            }
        }
        Anchor::Child => {
            x = if b.right() + width <= right || right - b.right() >= b.left() - margin {
                b.right()
            } else {
                b.left() - width
            }
        }
        Anchor::Point => {}
    }
    Bounds::new(
        point(
            x.min(right - width).max(margin),
            y.min(bottom - height).max(margin),
        ),
        size(width, height),
    )
}

impl Ui<'_> {
    pub(in crate::workspace) fn popover_frame(&self, i: usize, height: f32) -> Bounds<Pixels> {
        let s = self.skin;
        let b = self
            .ws
            .anchors
            .bounds
            .borrow()
            .get(&Trigger::Swatch(i))
            .copied()
            .unwrap_or_default();
        place(
            Anchor::Child,
            b,
            size(s.px(294.), s.px(height)),
            size(s.px(self.width), s.px(self.height)),
            s.px(6.),
        )
    }
    pub(crate) fn measured(&self, b: ControlDiv, id: Trigger) -> ControlDiv {
        if self.ws.is_open(id) {
            self.ws.has_trigger.set(true)
        }
        let owner = self.owner.clone();
        b.child(
            gpui::canvas(
                move |bounds, w, cx| {
                    if let Some(view) = owner.upgrade() {
                        // An absolutely positioned canvas measures the padding box.
                        let bounds = if matches!(
                            id,
                            Trigger::Property(_) | Trigger::Setting(_) | Trigger::Status
                        ) {
                            bounds.dilate(px(1.))
                        } else {
                            bounds
                        };
                        let v = view.read(cx);
                        let old = v.anchors.bounds.borrow_mut().insert(id, bounds);
                        if v.is_open(id) && old != Some(bounds) {
                            let visible = bounds.intersects(&w.content_mask().bounds);
                            w.on_next_frame(move |w, cx| {
                                view.update(cx, |v, cx| {
                                    if !visible && v.is_open(id) {
                                        v.dismiss_popup(w, cx)
                                    } else {
                                        cx.notify()
                                    }
                                })
                            });
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }
    fn menu_size(&self, l: &Level, w: &Window) -> Size<Pixels> {
        let s = self.skin;
        let width = |text: &str, shortcut: bool| {
            let mut style = w.text_style();
            if shortcut {
                style.font_family = mono().into()
            }
            // Project names and paths can contain newlines. GPUI shapes one line at a time.
            let text = text.lines().next().unwrap_or_default();
            w.text_system()
                .shape_line(
                    text.to_owned().into(),
                    s.px(if shortcut { 11. } else { 13. }),
                    &[style.to_run(text.len())],
                    None,
                )
                .width
        };
        let mut title = s.px(100.);
        let mut hint = px(0.);
        let mut height = s.px(8.) + px(2.);
        for item in &l.items {
            title = title.max(width(&item.label, false));
            if !item.hint.is_empty() {
                hint = hint.max(width(&item.hint, true) + s.px(12.))
            }
            height += if item.label.is_empty() {
                s.px(6.) + px(1.)
            } else {
                s.height()
            };
        }
        size((title + hint + s.px(74.)).min(s.px(520.)), height)
    }
    pub(in crate::workspace) fn popup_menu(&self, p: &Popup, w: &Window) -> Div {
        let s = self.skin;
        let owner = self.owner.clone();
        let top = if p.bar().is_some() {
            s.px(s.m.menu)
        } else {
            px(0.)
        };
        let mut layer = div().absolute().inset_0().child(
            div()
                .absolute()
                .inset_0()
                .top(top)
                .occlude()
                .on_any_mouse_down(move |_, w, cx| {
                    let _ = owner.update(cx, |v, cx| v.dismiss_popup(w, cx));
                    cx.stop_propagation();
                    w.prevent_default();
                }),
        );
        let Some(mut b) = p.root_bounds(&self.ws.anchors) else {
            // A resized toolbar can replace an open control with overflow.
            let owner = self.owner.clone();
            let trigger = p.trigger;
            w.on_next_frame(move |w, cx| {
                let _ = owner.update(cx, |v, cx| {
                    if v.popup.as_ref().is_some_and(|p| p.trigger == trigger) {
                        v.dismiss_popup(w, cx)
                    }
                });
            });
            return layer;
        };
        let mut anchor = match p.trigger {
            Some(Trigger::Bar(_)) => Anchor::Bar,
            Some(_) => Anchor::Field,
            None => Anchor::Point,
        };
        for (depth, l) in p.levels.iter().enumerate() {
            let mut ideal = self.menu_size(l, w);
            if matches!(anchor, Anchor::Field) {
                ideal.width = ideal.width.max(b.size.width)
            }
            let frame = place(anchor, b, ideal, w.viewport_size(), s.px(4.));
            let mut list = column()
                .absolute()
                .left(frame.left())
                .top(frame.top())
                .w(frame.size.width)
                .h(frame.size.height)
                .p(s.medium())
                .rounded(s.medium())
                .shadow_md()
                .occlude()
                .bg(color(s.p.elevated))
                .border_1()
                .border_color(color(s.p.hairline))
                .debug_selector(|| format!("menu-{depth}"))
                .id(("menu", depth))
                .track_scroll(&l.scroll)
                .overflow_y_scroll();
            for (n, item) in l.items.iter().enumerate() {
                if item.label.is_empty() {
                    list = list.child(
                        div()
                            .flex_shrink_0()
                            .h(px(1.))
                            .my(s.small())
                            .bg(color(s.p.hairline)),
                    );
                    continue;
                }
                let hot = l.cursor == Some(n);
                let owner = self.owner.clone();
                let exit = owner.clone();
                let mut row = self
                    .button(
                        "",
                        if hot { Button::Selected } else { Button::Ghost },
                        item.enabled,
                        Action::MenuRow(depth, n),
                    )
                    .w_full()
                    .justify_start()
                    .child(
                        label(if item.checked { "✓" } else { "" })
                            .w(s.px(14.))
                            .flex_shrink_0(),
                    )
                    .child(label(item.label.clone()).flex_1())
                    .when(!item.hint.is_empty(), |d| {
                        d.child(keycap(s, item.hint.clone()))
                    })
                    .child(
                        label(if matches!(item.action, Action::Popup(_)) {
                            "▸"
                        } else {
                            ""
                        })
                        .w(s.px(10.))
                        .flex_shrink_0(),
                    )
                    .on_mouse_move(move |e, _, cx| {
                        let _ = owner.update(cx, |v, cx| v.hover_row(depth, n, e.position, cx));
                    })
                    .on_mouse_exit(move |_, _, cx| {
                        let _ = exit.update(cx, |v, _| {
                            if let Some(p) = &mut v.popup
                                && p.pending.as_ref().is_some_and(|(id, _)| *id == (depth, n))
                            {
                                p.pending = None
                            }
                        });
                    });
                if item.label.chars().count() > 40 {
                    row = hint(row, s, item.label.clone())
                }
                list = list.child(row)
            }
            layer = layer.child(list);
            if let Some(i) = l.cursor
                && let Some(row) = l.scroll.bounds_for_item(i)
            {
                b = Bounds::new(
                    point(frame.left(), row.top() + l.scroll.offset().y),
                    size(frame.size.width, row.size.height),
                );
                anchor = Anchor::Child;
            } else {
                break;
            }
        }
        layer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }
    #[test]
    fn both_ends_of_a_trigger_open_flush_below_its_measured_box() {
        let anchors = Anchors::default();
        let trigger = Trigger::Bar(0);
        anchors
            .bounds
            .borrow_mut()
            .insert(trigger, rect(8., 0., 46., 36.));
        for x in [9., 53.] {
            let popup = Popup::new(Some(trigger), point(px(x), px(9.)), vec![], None);
            let b = place(
                Anchor::Bar,
                popup.root_bounds(&anchors).unwrap(),
                size(px(300.), px(240.)),
                size(px(640.), px(480.)),
                px(4.),
            );
            assert_eq!(b, rect(8., 36., 300., 240.))
        }
    }
    #[test]
    fn siblings_replace_the_root_while_fields_and_context_menus_ignore_scrubs() {
        let mut popup = Popup::new(Some(Trigger::Bar(0)), Default::default(), vec![], None);
        for i in [1, 3, 4, 0] {
            assert!(popup.scrubs_to(i));
            popup.switch_bar(i, vec![Item::new(i.to_string(), Action::Grid)]);
            assert!(!popup.scrubs_to(i));
            assert_eq!(popup.levels.len(), 1);
            assert_eq!(popup.levels[0].items[0].label, i.to_string());
        }
        assert!(matches!(popup.key("left"), Navigation::Root(6)));
        assert!(matches!(popup.key("right"), Navigation::Root(1)));
        for trigger in [None, Some(Trigger::Property(1))] {
            popup.trigger = trigger;
            assert!(!popup.scrubs_to(2));
        }
    }
    #[test]
    fn nested_keyboard_navigation_preserves_parent_scroll_and_skips_disabled() {
        let mut p = Popup::new(
            Some(Trigger::Bar(3)),
            Default::default(),
            vec![
                Item::new("one", Action::Grid),
                Item::separator(),
                Item::new("off", Action::Close).enabled(false),
                Item::new(
                    "rates",
                    Action::Popup(vec![
                        Item::new("1", Action::Grid),
                        Item::new("2", Action::Clear).selected(true),
                    ]),
                ),
            ],
            None,
        );
        p.key("down");
        assert_eq!(p.levels[0].cursor, Some(3));
        p.key("home");
        assert_eq!(p.levels[0].cursor, Some(0));
        p.key("end");
        p.levels[0].scroll.set_offset(point(px(0.), px(-38.)));
        for back in ["left", "escape"] {
            p.key("right");
            assert_eq!(p.levels.len(), 2);
            assert_eq!(p.levels[1].cursor, Some(1));
            assert!(matches!(p.key("enter"), Navigation::Run(Action::Clear)));
            assert!(matches!(p.key(back), Navigation::Stay));
            assert_eq!(p.levels[0].cursor, Some(3));
            assert_eq!(p.levels[0].scroll.offset().y, px(-38.));
        }
        assert!(matches!(p.key("escape"), Navigation::Close));
        assert_eq!(reset_chord(true), "Cmd+0");
        assert_eq!(reset_chord(false), "Ctrl+0");
    }
    #[test]
    fn flyout_flips_and_aim_triangle_is_directional() {
        let frame = |kind, b| {
            place(
                kind,
                b,
                size(px(160.), px(180.)),
                size(px(640.), px(440.)),
                px(4.),
            )
        };
        let right = frame(Anchor::Child, rect(50., 110., 200., 30.));
        let left = frame(Anchor::Child, rect(410., 110., 200., 30.));
        assert_eq!(right, rect(250., 110., 160., 180.));
        assert_eq!(left, right);
        let point_at = |x, y| point(px(x), px(y));
        assert!(toward(point_at(120., 130.), point_at(195., 155.), right));
        assert!(!toward(point_at(120., 130.), point_at(110., 155.), right));
        assert!(toward(point_at(490., 130.), point_at(445., 170.), left));
        let above = frame(Anchor::Field, rect(15., 390., 105., 26.));
        assert_eq!(above.bottom(), px(390.));
        assert_eq!(
            frame(Anchor::Point, rect(630., 433., 0., 0.)).bottom(),
            px(436.)
        )
    }
}
