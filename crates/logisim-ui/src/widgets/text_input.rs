//! Native input handler. All internal offsets are UTF-8 boundaries. The
//! platform alone uses UTF-16, including for marked text and selections.
use super::*;
use gpui::{
    ClipboardItem, ContentMask, ElementInputHandler, EntityInputHandler, ShapedLine, TextAlign,
    UTF16Selection, fill, point, size,
};
use std::{cell::RefCell, ops::Range};

#[derive(PartialEq, Debug)]
pub(crate) enum Edit {
    Commit,
    Cancel,
    Changed,
    Handled,
    Pass,
}

struct Snapshot {
    text: String,
    anchor: usize,
    head: usize,
}
pub(crate) struct Draft {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    scroll: std::cell::Cell<Point<Pixels>>,
    over_limit: bool,
    pub color_len: Option<usize>,
    pub input_bits: Option<u8>,
    pub spin: Option<Number>,
    blink: Option<gpui::Task<()>>,
    caret: bool,
    pub text: String,
    pub original: String,
    pub multi: bool,
    limit: usize,
    anchor: usize,
    head: usize,
    mark: Option<Range<usize>>,
    layout: RefCell<Vec<Line>>,
    pub selecting: bool,
}
struct Line {
    layout: ShapedLine,
    range: Range<usize>,
    origin: Point<Pixels>,
    height: Pixels,
}
impl Draft {
    pub fn new(text: String, limit: usize, multi: bool) -> Self {
        Self {
            undo: vec![],
            redo: vec![],
            scroll: Default::default(),
            over_limit: false,
            color_len: None,
            input_bits: None,
            spin: None,
            blink: None,
            caret: true,
            head: text.len(),
            original: text.clone(),
            text,
            multi,
            limit,
            anchor: 0,
            mark: None,
            layout: RefCell::default(),
            selecting: false,
        }
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            head: self.head,
        }
    }
    fn restore(&mut self, redo: bool) -> Edit {
        let now = self.snapshot();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(old) = from.pop() else {
            return Edit::Handled;
        };
        to.push(now);
        self.text = old.text;
        self.anchor = old.anchor;
        self.head = old.head;
        self.over_limit = false;
        self.wake();
        Edit::Changed
    }
    pub fn invalid(&self) -> bool {
        self.color_len.is_some_and(|len| {
            self.over_limit
                || self.text.len() != len * 2
                || !self.text.bytes().all(|b| b.is_ascii_hexdigit())
        }) || self.input_bits.is_some_and(|bits| {
            self.over_limit
                || (self.original != self.text
                    && logisim_editor::simulation::parse_input(&self.text, bits).is_none())
        }) || self.spin.is_some_and(|n| n.parse(&self.text).is_none())
    }
    pub fn wake(&mut self) {
        self.blink = None;
        self.caret = true
    }
    pub fn blink(&mut self, active: bool, cx: &mut Context<GpuiWorkspace>) {
        if !active || self.mark.is_some() || !self.selection().is_empty() || self.selecting {
            self.wake();
        } else if self.blink.is_none() {
            self.blink = Some(cx.spawn(async move |weak, cx| {
                let mut delay = 750;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(delay))
                        .await;
                    let result = weak.update_in(cx, |v, w, cx| {
                        if !w.is_window_active() || !v.focus.is_focused(w) {
                            return false;
                        }
                        let Some((_, d)) = &mut v.edit else {
                            return false;
                        };
                        d.caret = !d.caret;
                        cx.notify();
                        true
                    });
                    if !matches!(result, Ok(true)) {
                        break;
                    }
                    delay = 530;
                }
            }))
        }
    }
    pub(crate) fn composing(&self) -> bool {
        self.mark.is_some()
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.head.max(self.anchor)
    }
    fn offset(&self, n: usize) -> Option<usize> {
        let mut units = 0;
        for (i, c) in self.text.char_indices() {
            if units == n {
                return Some(i);
            }
            units += c.len_utf16()
        }
        (units == n).then_some(self.text.len())
    }
    fn bytes(&self, r: Range<usize>) -> Option<Range<usize>> {
        (r.start <= r.end).then_some(self.offset(r.start)?..self.offset(r.end)?)
    }
    fn units(&self, r: Range<usize>) -> Range<usize> {
        self.text[..r.start].encode_utf16().count()..self.text[..r.end].encode_utf16().count()
    }
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        marked: bool,
        selection: Option<Range<usize>>,
    ) -> bool {
        let r = if let Some(r) = range {
            let Some(r) = self.bytes(r) else { return false };
            r
        } else {
            self.mark.clone().unwrap_or_else(|| self.selection())
        };
        let s = if self.color_len.is_some() && r.start == 0 && !marked {
            s.trim().strip_prefix('#').unwrap_or(s.trim())
        } else {
            s
        };
        let available = self
            .limit
            .saturating_sub(self.text.chars().count() - self.text[r.clone()].chars().count());
        let mut chars = s
            .chars()
            .filter(|c| *c != '\r' && (self.multi || *c != '\n'));
        let value: String = chars.by_ref().take(available).collect();
        self.over_limit = chars.next().is_some();
        self.wake();
        // Keep a single undo point across all updates to a marked range.
        if self.mark.is_none() && self.text[r.clone()] != value {
            self.undo.push(self.snapshot());
            self.redo.clear();
            while self.undo.len() > 64
                || self.undo.len() > 1
                    && self.undo.iter().map(|x| x.text.len()).sum::<usize>() > 1024 * 1024
            {
                self.undo.remove(0);
            }
        }
        let end = r.start + value.len();
        self.text.replace_range(r.clone(), &value);
        self.mark = marked.then_some(r.start..end);
        let start = self.text[..r.start].encode_utf16().count();
        let selected = selection
            .filter(|s| s.start <= s.end && s.end <= value.encode_utf16().count())
            .and_then(|s| self.bytes(start + s.start..start + s.end))
            .unwrap_or(end..end);
        self.anchor = selected.start;
        self.head = selected.end;
        true
    }
    fn move_to(&mut self, at: usize, shift: bool) {
        self.wake();
        if self.text.is_char_boundary(at) {
            self.head = at;
            if !shift {
                self.anchor = at
            }
        }
    }
    fn line_start(&self) -> usize {
        self.text[..self.head].rfind('\n').map_or(0, |i| i + 1)
    }
    fn line_end(&self) -> usize {
        self.text[self.head..]
            .find('\n')
            .map_or(self.text.len(), |i| i + self.head)
    }
    fn word(&self, forward: bool) -> usize {
        let mut at = self.head;
        if forward {
            for c in self.text[at..].chars().take_while(|c| !word_char(*c)) {
                at += c.len_utf8()
            }
            for c in self.text[at..].chars().take_while(|c| word_char(*c)) {
                at += c.len_utf8()
            }
        } else {
            for c in self.text[..at].chars().rev().take_while(|c| !word_char(*c)) {
                at -= c.len_utf8()
            }
            for c in self.text[..at].chars().rev().take_while(|c| word_char(*c)) {
                at -= c.len_utf8()
            }
        }
        at
    }
    fn step(&mut self, mut n: Number, up: bool, shift: bool) -> Edit {
        let Some(value) = n.parse(&self.text) else {
            return Edit::Handled;
        };
        n.value = value;
        n.value = n.offset(if up { 1 } else { -1 } * if shift { 10 } else { 1 });
        self.replace(
            Some(0..self.text.encode_utf16().count()),
            &n.format(),
            false,
            None,
        );
        Edit::Changed
    }
    fn key(&mut self, k: &str, cmd: bool, shift: bool, word: bool) -> Edit {
        if self.mark.is_some() {
            return Edit::Pass;
        }
        self.wake();
        if cmd && k.eq_ignore_ascii_case("z") {
            return self.restore(shift);
        }
        if word && matches!(k, "left" | "right" | "backspace" | "delete") {
            let at = self.word(matches!(k, "right" | "delete"));
            if matches!(k, "left" | "right") {
                self.move_to(at, shift);
                return Edit::Handled;
            }
            if self.selection().is_empty() {
                self.anchor = at
            }
        }
        if let Some(n) = self.spin
            && matches!(k, "up" | "down")
        {
            return self.step(n, k == "up", shift);
        }
        let left = self.text[..self.head]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.text[self.head..]
            .chars()
            .next()
            .map_or(self.head, |c| self.head + c.len_utf8());
        let r = self.selection();
        match k {
            "escape" => return Edit::Cancel,
            "enter" if self.multi && !cmd => {
                self.replace(None, "\n", false, None);
                return Edit::Changed;
            }
            "enter" | "tab" | "iso_left_tab" => return Edit::Commit,
            "a" if cmd => {
                self.anchor = 0;
                self.head = self.text.len()
            }
            "left" => self.move_to(
                if cmd {
                    self.line_start()
                } else if !shift && !r.is_empty() {
                    r.start
                } else {
                    left
                },
                shift,
            ),
            "right" => self.move_to(
                if cmd {
                    self.line_end()
                } else if !shift && !r.is_empty() {
                    r.end
                } else {
                    right
                },
                shift,
            ),
            "home" => self.move_to(if cmd { 0 } else { self.line_start() }, shift),
            "end" => self.move_to(
                if cmd {
                    self.text.len()
                } else {
                    self.line_end()
                },
                shift,
            ),
            "up" | "down" => {
                let position = self.bounds(self.head).map(|b| {
                    point(
                        b.origin.x,
                        if k == "up" {
                            b.origin.y - b.size.height * 0.5
                        } else {
                            b.origin.y + b.size.height * 1.5
                        },
                    )
                });
                if let Some(i) = position.and_then(|p| self.hit(p)) {
                    self.move_to(i, shift)
                }
            }
            "backspace" | "delete" => {
                if r.is_empty() {
                    self.anchor = if k == "backspace" { left } else { right }
                }
                self.replace(None, "", false, None);
                return Edit::Changed;
            }
            _ => return Edit::Pass,
        }
        Edit::Handled
    }
    pub fn handle(&mut self, e: &gpui::KeyDownEvent, cx: &mut App) -> Edit {
        let k = &e.keystroke;
        let cmd = if cx.platform_info().is_mac() {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        if self.mark.is_some() || e.prefer_character_input {
            return Edit::Pass;
        }
        if cmd {
            match k.key.as_str() {
                "c" | "x" => {
                    let r = self.selection();
                    if !r.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(self.text[r].into()));
                        if k.key == "x" {
                            self.replace(None, "", false, None);
                            return Edit::Changed;
                        }
                    }
                    return Edit::Handled;
                }
                "v" => {
                    if let Some(s) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace(None, &s, false, None);
                    }
                    return Edit::Changed;
                }
                _ => {}
            }
        }
        let word = if cx.platform_info().is_mac() {
            k.modifiers.alt
        } else {
            k.modifiers.control
        };
        self.key(
            crate::input::control_key(&k.key),
            cmd,
            k.modifiers.shift,
            word,
        )
    }
    fn hit(&self, p: Point<Pixels>) -> Option<usize> {
        let lines = self.layout.borrow();
        let l = lines
            .iter()
            .find(|l| p.y < l.origin.y + l.height)
            .or_else(|| lines.last())?;
        let index = l.range.start + l.layout.closest_index_for_x(p.x - l.origin.x);
        self.text.is_char_boundary(index).then_some(index)
    }
    fn press(&mut self, p: Point<Pixels>, extend: bool, count: usize) {
        if self.mark.is_none()
            && let Some(i) = self.hit(p)
        {
            self.press_at(i, extend, count)
        }
    }
    fn press_at(&mut self, i: usize, extend: bool, count: usize) {
        self.move_to(i, extend);
        self.selecting = true;
        if count >= 3 {
            self.anchor = self.line_start();
            self.head = self.line_end();
        } else if count == 2 {
            self.anchor = i;
            let classify = |c: char| (word_char(c), c.is_whitespace());
            if let Some(c) = self.text[i..]
                .chars()
                .next()
                .or_else(|| self.text[..i].chars().next_back())
            {
                let same = |v: &char| *v != '\n' && classify(*v) == classify(c);
                for ch in self.text[..i].chars().rev().take_while(same) {
                    self.anchor -= ch.len_utf8()
                }
                for ch in self.text[i..].chars().take_while(same) {
                    self.head += ch.len_utf8()
                }
            }
        }
    }
    pub fn select(&mut self, p: Point<Pixels>, extend: bool) {
        if self.mark.is_none()
            && let Some(i) = self.hit(p)
        {
            self.move_to(i, extend);
            self.selecting = true
        }
    }
    fn bounds(&self, i: usize) -> Option<Bounds<Pixels>> {
        let lines = self.layout.borrow();
        let l = lines
            .iter()
            .find(|l| l.range.start <= i && i <= l.range.end)?;
        Some(Bounds::new(
            point(
                l.origin.x + l.layout.x_for_index(i - l.range.start),
                l.origin.y,
            ),
            size(px(1.), l.height),
        ))
    }
    fn placeholder(&self, hint: &str) -> bool {
        self.text.is_empty() && !hint.is_empty()
    }
    fn paint(
        &self,
        b: Bounds<Pixels>,
        skin: Skin,
        hint: &str,
        active: bool,
        w: &mut Window,
        cx: &mut App,
    ) {
        let h = skin.px(18.);
        let mut style = w.text_style();
        if self.spin.is_some() {
            style.font_family = mono().into()
        }
        let mut start = 0;
        let mut lines = Vec::new();
        for s in self.text.split('\n') {
            let line = w.text_system().shape_line(
                s.to_owned().into(),
                skin.px(13.),
                &[style.to_run(s.len())],
                None,
            );
            let y = h * (lines.len() as f32);
            lines.push(Line {
                layout: line,
                range: start..start + s.len(),
                origin: point(px(0.), y),
                height: h,
            });
            start += s.len() + 1;
        }
        let caret = lines.iter().find(|l| l.range.end >= self.head).unwrap();
        let old = self.scroll.get();
        let x = caret.layout.x_for_index(self.head - caret.range.start);
        let width = lines
            .iter()
            .map(|l| l.layout.width)
            .max()
            .unwrap_or_default();
        let dx = if self.spin.is_some() && width + px(2.) <= b.size.width {
            width + px(2.) - b.size.width
        } else {
            follow(old.x, x, b.size.width, skin.px(8.), width + px(2.))
        };
        let dy = follow(
            old.y,
            caret.origin.y,
            b.size.height - h,
            px(0.),
            h * (lines.len() - 1) as f32,
        );
        self.scroll.set(point(dx, dy));
        let baseline = if self.multi {
            px(0.)
        } else {
            (b.size.height - h) * 0.5
        };
        let r = self.selection();
        w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
            if self.placeholder(hint) {
                style.color = color(skin.p.muted).into();
                let placeholder = w.text_system().shape_line(
                    hint.to_owned().into(),
                    skin.px(13.),
                    &[style.to_run(hint.len())],
                    None,
                );
                let _ = placeholder.paint(
                    point(b.left(), b.top() + baseline),
                    h,
                    TextAlign::Left,
                    None,
                    w,
                    cx,
                );
            }
            for line in &mut lines {
                line.origin += point(b.origin.x - dx, b.origin.y - dy + baseline);
                if line.origin.y + h < b.origin.y || line.origin.y > b.bottom() {
                    continue;
                }
                let x = |i: usize| {
                    line.origin.x
                        + line.layout.x_for_index(
                            i.clamp(line.range.start, line.range.end) - line.range.start,
                        )
                };
                if !r.is_empty() && r.start <= line.range.end && r.end >= line.range.start {
                    w.paint_quad(fill(
                        Bounds::new(
                            point(x(r.start), line.origin.y),
                            size((x(r.end) - x(r.start)).max(px(2.)), h),
                        ),
                        color(skin.a.selected),
                    ));
                }
                let _ = line
                    .layout
                    .paint(line.origin, h, TextAlign::Left, None, w, cx);
                if let Some(mark) = &self.mark
                    && mark.start <= line.range.end
                    && mark.end >= line.range.start
                {
                    w.paint_quad(fill(
                        Bounds::new(
                            point(x(mark.start), line.origin.y + h - px(1.)),
                            size(x(mark.end) - x(mark.start), px(1.)),
                        ),
                        color(skin.a.base),
                    ));
                }
                if active
                    && self.caret
                    && r.is_empty()
                    && line.range.start <= self.head
                    && self.head <= line.range.end
                {
                    w.paint_quad(fill(
                        Bounds::new(point(x(self.head), line.origin.y), size(px(1.5), h)),
                        color(skin.a.base),
                    ));
                }
            }
        });
        *self.layout.borrow_mut() = lines;
    }
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn follow(
    current: Pixels,
    at: Pixels,
    viewport: Pixels,
    margin: Pixels,
    content: Pixels,
) -> Pixels {
    let span = viewport.max(px(0.));
    let m = margin.min(span * 0.5);
    current
        .min(at - m)
        .max(at + m - span)
        .min(content - span)
        .max(px(0.))
}

impl EntityInputHandler for GpuiWorkspace {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let d = &self.edit.as_ref()?.1;
        Some(d.text[d.bytes(r)?].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let d = &self.edit.as_ref()?.1;
        Some(UTF16Selection {
            range: d.units(d.selection()),
            reversed: d.anchor > d.head,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let d = &self.edit.as_ref()?.1;
        Some(d.units(d.mark.clone()?))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, d)) = &mut self.edit {
            d.mark = None;
            self.text_changed(cx)
        }
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, d)) = &mut self.edit
            && d.replace(r, s, false, None)
        {
            self.text_changed(cx)
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, d)) = &mut self.edit
            && d.replace(r, s, true, sel)
        {
            cx.notify()
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let d = &self.edit.as_ref()?.1;
        d.bounds(d.offset(r.start)?)
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let d = &self.edit.as_ref()?.1;
        let i = d.hit(p)?;
        d.text.get(..i).map(|s| s.encode_utf16().count())
    }
    fn accepts_text_input(&self, w: &mut Window, _: &mut Context<Self>) -> bool {
        self.edit.is_some() && self.focus.is_focused(w) && !self.host_blocked()
    }
}

impl Ui<'_> {
    pub(crate) fn text_field(
        &self,
        field: Field,
        value: String,
        limit: usize,
        multi: bool,
        placeholder: &str,
    ) -> Div {
        let skin = self.skin;
        let owner = self.owner.clone();
        let press = owner.clone();
        let hint = placeholder.to_owned();
        let spin = field.spin(self.model.settings);
        let suffix = field.unit();
        let mut frame = skin.input_frame(false, multi);
        let Some((_, draft)) = self
            .ws
            .edit
            .as_ref()
            .filter(|(key, _)| self.control_scope.get() && *key == field)
        else {
            // The very first press uses the shaped lines that are on screen,
            // including numeric alignment. Preserve them for an immediate drag.
            let mut display = Draft::new(value.clone(), limit, multi);
            display.head = 0;
            display.spin = spin;
            let display = std::rc::Rc::new(display);
            let layout = display.clone();
            return frame
                .debug_selector(|| {
                    if value.is_empty() {
                        placeholder.to_owned()
                    } else {
                        value.clone()
                    }
                })
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| layout.paint(b, skin, &hint, false, w, cx),
                    )
                    .flex_1()
                    .h_full(),
                )
                .when_some(suffix, |r, u| {
                    r.child(label(u).text_color(color(skin.p.muted)))
                })
                .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                    let _ = press.update(cx, |v, cx| {
                        v.start_text(field.clone(), value.clone(), limit, multi, w, cx);
                        if let Some((_, d)) = &mut v.edit {
                            d.layout.replace(display.layout.take());
                            d.press(e.position, false, e.click_count)
                        }
                    });
                    cx.stop_propagation()
                });
        };
        self.ws.visible_draft.set(true);
        let out = owner.clone();
        let problem = if draft.invalid()
            && let Some(n) = draft.color_len
        {
            Some(logisim_editor::tf!("Enter {} hex digits", n * 2))
        } else if draft.invalid()
            && let Some(n) = draft.input_bits
        {
            Some(logisim_editor::tf!(
                "Enter a hexadecimal value within {} bits.",
                n
            ))
        } else if draft.over_limit {
            Some(logisim_editor::tf!("Limit reached ({} characters)", limit))
        } else if draft.invalid() {
            Some(logisim_editor::i18n::tr("Invalid number · Esc to cancel").into())
        } else {
            None
        };
        frame = skin
            .input_frame(true, multi)
            .debug_selector(|| {
                if draft.placeholder(placeholder) {
                    placeholder.to_owned()
                } else {
                    draft.text.clone()
                }
            })
            .when(problem.is_some(), |d| d.border_color(color(skin.p.danger)))
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                let _ = press.update(cx, |v, cx| {
                    if let Some((_, d)) = &mut v.edit {
                        d.press(e.position, e.modifiers.shift, e.click_count);
                        cx.notify()
                    }
                });
                cx.stop_propagation()
            })
            .on_mouse_down_out(move |_, w, cx| {
                let _ = out.update(cx, |v, cx| {
                    if v.edit.as_ref().is_some_and(|(_, d)| d.invalid()) {
                        cx.stop_propagation();
                        w.prevent_default()
                    } else {
                        v.finish_text(Edit::Commit, w, cx)
                    }
                });
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        if let Some(entity) = owner.upgrade() {
                            entity.update(cx, |v, cx| {
                                if let Some((_, d)) = &v.edit {
                                    let handle = v.focus.clone();
                                    d.paint(
                                        b,
                                        skin,
                                        &hint,
                                        w.is_window_active() && handle.is_focused(w),
                                        w,
                                        cx,
                                    );
                                    w.handle_input(
                                        &handle,
                                        ElementInputHandler::new(b, entity.clone()),
                                        cx,
                                    )
                                }
                            });
                        }
                    },
                )
                .flex_1()
                .h_full(),
            )
            .when_some(suffix, |r, u| {
                r.child(label(u).text_color(color(skin.p.muted)))
            });
        if let Some(problem) = problem {
            column().flex_1().child(frame.flex_none().w_full()).child(
                div()
                    .text_size(skin.px(11.))
                    .text_color(color(skin.p.danger))
                    .debug_selector(|| problem.clone())
                    .child(problem),
            )
        } else {
            frame
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_paste_normalizes_before_enforcing_the_channel_limit() {
        let mut d = Draft::new("999999".into(), 6, false);
        d.color_len = Some(3);
        d.replace(None, "#12AB34", false, None);
        assert_eq!(d.text, "12AB34");
        assert!(!d.invalid());
        for v in ["#12AB345", "#12ZZ34", "#123", "##12345"] {
            d.replace(Some(0..d.text.len()), v, false, None);
            assert!(d.invalid(), "{v}");
        }
    }
    #[test]
    fn selection_replacement_and_marked_cjk() {
        let mut d = Draft::new("x🙂z".into(), 12, false);
        assert!(!d.replace(Some(1..2), "", false, None));
        assert!(d.replace(Some(1..3), "中文", true, Some(1..2)));
        assert_eq!(d.units(d.selection()), 2..3);
        assert_eq!(d.key("enter", false, false, false), Edit::Pass);
        assert!(d.replace(None, "汉", false, None));
        assert_eq!(d.text, "x汉z");
        d.key("left", false, true, false);
        assert_eq!(&d.text[d.selection()], "汉");
        d.key("backspace", false, false, false);
        assert_eq!(d.text, "xz");
    }
    #[test]
    fn first_press_hits_shaped_utf8_boundaries_and_starts_a_drag() {
        let mut d = Draft::new("W中i".into(), 12, false);
        let mut layout = ShapedLine::default();
        *layout = std::sync::Arc::new(gpui::LineLayout {
            len: 5,
            width: px(30.),
            runs: vec![gpui::ShapedRun {
                font_id: gpui::FontId(0),
                glyphs: gpui::ShapedGlyphs::from_vec(
                    [(0, 0.), (1, 11.), (4, 26.)]
                        .map(|(index, x)| gpui::ShapedGlyph {
                            id: gpui::GlyphId(1),
                            index,
                            position: point(px(x), px(0.)),
                            is_emoji: false,
                        })
                        .to_vec(),
                ),
            }],
            ..Default::default()
        });
        d.layout.borrow_mut().push(Line {
            layout,
            range: 0..5,
            origin: point(px(100.), px(10.)),
            height: px(18.),
        });
        d.press(point(px(112.), px(15.)), false, 1);
        assert!(d.selecting);
        assert_eq!(d.selection(), 1..1);
        d.select(point(px(125.), px(14.)), true);
        assert_eq!(&d.text[d.selection()], "中")
    }
    #[test]
    fn word_and_line_clicks_and_local_history() {
        let mut d = Draft::new("a 字母\nnext".into(), 20, true);
        d.press_at(5, false, 2);
        assert_eq!(&d.text[d.selection()], "字母");
        d.replace(None, "word", false, None);
        d.key("z", true, false, false);
        assert_eq!(d.text, d.original);
        d.key("z", true, true, false);
        assert_eq!(d.text, "a word\nnext");
        d.press_at(2, false, 3);
        assert_eq!(&d.text[d.selection()], "a word");
        d.key("left", true, false, true);
        assert_eq!(d.head, 2);
        d.key("right", false, false, true);
        assert_eq!(d.head, 6);
        d.key("backspace", true, false, true);
        assert_eq!(d.text, "a \nnext")
    }
    #[test]
    fn empty_focus_retains_hint_and_over_limit_edits_are_reported() {
        let mut d = Draft::new(String::new(), 3, false);
        d.press_at(0, false, 1);
        assert!(d.placeholder("Find"));
        d.replace(None, "a中文b", false, None);
        assert!(d.over_limit);
        assert!(!d.placeholder("Find"));
        d.key("backspace", false, false, false);
        assert!(!d.over_limit);
        assert_eq!(follow(px(35.), px(60.), px(90.), px(8.), px(300.)), px(35.));
        assert_eq!(
            follow(px(35.), px(140.), px(90.), px(8.), px(300.)),
            px(58.)
        );
    }
    #[test]
    fn arrows_step_live_draft_and_invalid_text_survives() {
        let mut d = Draft::new("30".into(), 10, false);
        d.spin = Some(Number {
            value: 30,
            min: 0,
            max: 100,
            step: 2,
            hex: false,
        });
        d.key("up", false, false, false);
        assert_eq!(d.text, "32");
        d.key("down", false, true, false);
        assert_eq!(d.text, "12");
        for bad in ["12x", "101"] {
            d.key("a", true, false, false);
            d.replace(None, bad, false, None);
            assert!(d.invalid());
            d.key("up", false, false, false);
            assert_eq!(d.text, bad);
        }
    }
    #[test]
    fn multiline_commit_and_cancel() {
        let mut d = Draft::new("start".into(), 20, true);
        d.key("end", false, false, false);
        d.key("enter", false, false, false);
        d.replace(None, "end", false, None);
        assert_eq!(d.text, "start\nend");
        assert_eq!(d.key("enter", true, false, false), Edit::Commit);
        assert_eq!(d.key("escape", false, false, false), Edit::Cancel);
        assert_eq!(d.original, "start");
        let mut single = Draft::new(String::new(), 3, false);
        single.replace(None, "ab\n字d", false, None);
        assert_eq!(single.text, "ab字");
        assert_eq!(single.key("enter", false, false, false), Edit::Commit)
    }
}
