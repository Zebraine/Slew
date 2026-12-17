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

pub(crate) struct Draft {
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
        let available = self
            .limit
            .saturating_sub(self.text.chars().count() - self.text[r.clone()].chars().count());
        let value: String = s
            .chars()
            .filter(|c| *c != '\r' && (self.multi || *c != '\n'))
            .take(available)
            .collect();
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
    fn key(&mut self, k: &str, cmd: bool, shift: bool) -> Edit {
        if self.mark.is_some() {
            return Edit::Pass;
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
            "enter" | "tab" => return Edit::Commit,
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
        self.key(&k.key, cmd, k.modifiers.shift)
    }
    fn hit(&self, p: Point<Pixels>) -> Option<usize> {
        let lines = self.layout.borrow();
        let l = lines
            .iter()
            .find(|l| p.y < l.origin.y + l.height)
            .or_else(|| lines.last())?;
        Some(l.range.start + l.layout.closest_index_for_x(p.x - l.origin.x))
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
    fn paint(&self, b: Bounds<Pixels>, skin: Skin, w: &mut Window, cx: &mut App) {
        let h = skin.px(18.);
        let style = w.text_style();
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
        let dx = (caret.layout.x_for_index(self.head - caret.range.start) - b.size.width + px(3.))
            .max(px(0.));
        let dy = (caret.origin.y + h - b.size.height).max(px(0.));
        let r = self.selection();
        w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
            for line in &mut lines {
                line.origin += point(b.origin.x - dx, b.origin.y - dy);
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
                if line.range.start <= self.head && self.head <= line.range.end {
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

pub(crate) fn text_input(skin: Skin, owner: WeakEntity<GpuiWorkspace>, multi: bool) -> Div {
    let press = owner.clone();
    let out = owner.clone();
    skin.input_frame(true, multi)
        .on_mouse_down(MouseButton::Left, move |e, _, cx| {
            let _ = press.update(cx, |v, cx| {
                if let Some((_, d)) = &mut v.edit {
                    d.select(e.position, e.modifiers.shift);
                    cx.notify()
                }
            });
            cx.stop_propagation()
        })
        .on_mouse_down_out(move |_, w, cx| {
            let _ = out.update(cx, |v, cx| v.finish_text(Edit::Commit, w, cx));
        })
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, cx| {
                    if let Some(entity) = owner.upgrade() {
                        entity.update(cx, |v, cx| {
                            if let Some((_, d)) = &v.edit {
                                let handle = v.focus.clone();
                                d.paint(b, skin, w, cx);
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
            .size_full(),
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_replacement_and_marked_cjk() {
        let mut d = Draft::new("x🙂z".into(), 12, false);
        assert!(!d.replace(Some(1..2), "", false, None));
        assert!(d.replace(Some(1..3), "中文", true, Some(1..2)));
        assert_eq!(d.units(d.selection()), 2..3);
        assert_eq!(d.key("enter", false, false), Edit::Pass);
        assert!(d.replace(None, "汉", false, None));
        assert_eq!(d.text, "x汉z");
        d.key("left", false, true);
        assert_eq!(&d.text[d.selection()], "汉");
        d.key("backspace", false, false);
        assert_eq!(d.text, "xz");
    }
    #[test]
    fn multiline_commit_and_cancel() {
        let mut d = Draft::new("start".into(), 20, true);
        d.key("end", false, false);
        d.key("enter", false, false);
        d.replace(None, "end", false, None);
        assert_eq!(d.text, "start\nend");
        assert_eq!(d.key("enter", true, false), Edit::Commit);
        assert_eq!(d.key("escape", false, false), Edit::Cancel);
        assert_eq!(d.original, "start");
        let mut single = Draft::new(String::new(), 3, false);
        single.replace(None, "ab\n字d", false, None);
        assert_eq!(single.text, "ab字");
        assert_eq!(single.key("enter", false, false), Edit::Commit)
    }
}
