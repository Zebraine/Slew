//! Schedule directory scans and present the latest result.
use super::*;
pub(super) use slew_app::dialogs::picker::LEGACY_WARNING;
pub(crate) use slew_app::dialogs::picker::Op;
use slew_app::dialogs::picker::{Effect, Key, LIMIT, Update};
impl GpuiWorkspace {
    pub(super) fn picker_key(
        &mut self,
        k: &str,
        cmd: bool,
        alt: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.panels.picker_key(k, cmd, alt, self.edit.is_some()) {
            Key::Ignore => return false,
            Key::Handled => {}
            Key::CancelEdit => {
                self.edit = None;
                cx.notify()
            }
            Key::Apply(op) => self.panel_event(Event::Picker(op), w, cx),
        }
        true
    }
    pub(super) fn picker_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let request = match self.panels.picker_action(op) {
            Effect::None => {
                cx.notify();
                return;
            }
            Effect::Edit(path) => {
                self.start_text(Field::Panel(Input::Directory), path, 4096, false, w, cx);
                return;
            }
            Effect::Reveal(i) => {
                self.panels
                    .picker_list
                    .scroll_to_item(i, gpui::ScrollStrategy::Center);
                cx.notify();
                return;
            }
            Effect::Resolve(r) => r,
        };
        let serial = request.serial;
        let op = request.op.clone();
        let task = cx
            .background_executor()
            .spawn(async move { request.resolve() });
        cx.spawn_in(w, async move |weak, cx| {
            let result = task.await;
            let _ = cx.update(|w, cx| {
                let _ = weak.update(cx, |v, cx| {
                    match v.panels.receive_picker(serial, &op, result) {
                        None => return,
                        Some(Update::Pick(path)) => v.respond(Response::Pick(path), w, cx),
                        Some(Update::List {
                            crumb,
                            changed,
                            filename,
                        }) => {
                            if let Some(current) = crumb {
                                v.panels.crumbs.scroll_to_item(2 * current)
                            }
                            if changed {
                                v.panels.picker_list = Default::default()
                            }
                            if let Some(filename) = filename {
                                v.start_text(
                                    Field::Panel(Input::Path),
                                    filename,
                                    4096,
                                    false,
                                    w,
                                    cx,
                                )
                            }
                        }
                        Some(Update::Error) => {}
                    }
                    cx.notify()
                });
            });
        })
        .detach();
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn picker_view(&self, p: &Picker) -> Div {
        let mode = p.mode;
        let s = self.skin;
        let (title, description) = mode.text();
        let mut top = self.line().child(tr(description));
        if let Mode::Save(current) = mode {
            for f in [Format::Lrs, Format::Circ] {
                top = top.child(self.button(
                    f.label(),
                    if f == current {
                        Button::Selected
                    } else {
                        Button::Secondary
                    },
                    !p.pending && !p.raw,
                    Action::Panel(Event::Picker(Op::Format(f))),
                ))
            }
        }
        let mut b = column().gap(s.gap()).child(top);
        if matches!(mode, Mode::Save(Format::Circ)) {
            b = b.child(self.note(tr(LEGACY_WARNING)))
        }
        let mut route = row().gap(s.small()).flex_shrink_0();
        let enabled = !p.pending && !p.raw;
        if p.raw {
            route = route
                .child(if p.pending {
                    label(&p.path).flex_1()
                } else {
                    self.field(Input::Directory, &p.path, 4096)
                })
                .child(self.btn("Go", !p.pending, Event::Picker(Op::Go)));
        } else {
            for (key, on, op) in [
                ("Back", p.back().is_some(), Op::Back),
                ("Forward", p.forward().is_some(), Op::Forward),
                ("Up", p.directory.parent().is_some(), Op::Up),
                ("Home", true, Op::Home),
                ("Refresh", true, Op::Refresh),
            ] {
                route = route.child(self.btn(key, enabled && on, Event::Picker(op)))
            }
            let mut crumbs = row()
                .id("path-spine")
                .track_scroll(&self.ws.panels.crumbs)
                .flex_1()
                .overflow_x_scroll()
                .gap(s.small())
                .bg(color(s.p.sunken));
            for path in p
                .directory
                .ancestors()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                if path.parent().is_some() {
                    crumbs = crumbs.child(self.note("›"))
                }
                crumbs = crumbs.child(
                    self.button(
                        name.clone(),
                        if path == p.directory {
                            Button::Selected
                        } else {
                            Button::Ghost
                        },
                        enabled,
                        Action::Panel(Event::Picker(Op::Visit(path.into()))),
                    )
                    .max_w(s.px(160.))
                    .debug_selector(|| format!("crumb/{name}")),
                );
            }
            route = route
                .child(crumbs)
                .child(self.btn("Path", enabled, Event::Picker(Op::Raw)))
        }
        b = b.child(route);
        if p.pending {
            b = b.child(self.note(tr("Loading…")))
        } else if p.scanned && p.entries().is_empty() {
            b = b.child(self.note(tr(if p.total == 0 {
                "Empty folder"
            } else {
                "No matching files"
            })))
        }
        if p.total > LIMIT {
            b=b.child(self.warning(tr("Showing matches from the first 10,000 entries. Type a full path to open other files.")))
        }
        if p.skipped > 0 {
            b = b.child(self.warning(tf!("Unreadable entries · {}", p.skipped)))
        }
        let owner = self.owner.clone();
        let list = gpui::uniform_list(
            ("directory", self.ws.panels.scan as usize),
            if p.pending { 0 } else { p.entries().len() },
            move |range, _, cx| {
                let Some(view) = owner.upgrade() else {
                    return vec![];
                };
                let Some(p) = view.read(cx).panels.picker() else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let (path, dir) = p.entries().get(i)?;
                        let name = path.file_name()?.to_string_lossy();
                        let icon = div()
                            .flex_shrink_0()
                            .w(s.px(14.))
                            .h(s.px(12.))
                            .rounded(s.px(2.))
                            .border_1()
                            .border_color(color(s.p.muted))
                            .when(*dir, |v| {
                                v.bg(color(s.a.selected))
                                    .border_color(color(s.a.selected_fg))
                                    .relative()
                                    .child(
                                        div()
                                            .absolute()
                                            .top(s.px(-3.))
                                            .w(s.px(7.))
                                            .h(s.px(3.))
                                            .bg(color(s.a.selected_fg)),
                                    )
                            })
                            .when(!*dir, |v| {
                                v.w(s.px(11.))
                                    .h(s.px(15.))
                                    .bg(color(s.p.inset))
                                    .p(s.px(2.))
                                    .child(
                                        div()
                                            .h(s.px(5.))
                                            .border_y_1()
                                            .border_color(color(s.p.muted)),
                                    )
                            });
                        let owner = owner.clone();
                        let mut cell = row()
                            .id(("entry", i))
                            .debug_selector(|| format!("entry/{name}"))
                            .w_full()
                            .h(s.height())
                            .px(s.gap())
                            .gap(s.gap())
                            .child(icon)
                            .child(
                                label(if *dir {
                                    format!("{name}/")
                                } else {
                                    name.to_string()
                                })
                                .flex_1(),
                            )
                            .child(
                                label(if *dir {
                                    tr("Folder").into()
                                } else {
                                    path.extension()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_uppercase()
                                })
                                .font_family(mono())
                                .w(s.px(68.)),
                            );
                        if p.cursor() == Some(i) {
                            cell = cell
                                .bg(color(s.a.selected))
                                .text_color(color(s.a.selected_fg))
                                .border_1()
                                .border_color(color(s.a.focus_ring))
                        }
                        Some(hint(
                            cell.cursor_pointer()
                                .hover(move |d| d.bg(color(s.a.soft)))
                                .on_click(move |e, w, cx| {
                                    let _ = owner.update(cx, |v, cx| {
                                        v.panel_event(
                                            Event::Picker(Op::Select(i, e.click_count() >= 2)),
                                            w,
                                            cx,
                                        )
                                    });
                                    cx.stop_propagation()
                                }),
                            s,
                            path.to_string_lossy().into(),
                        ))
                    })
                    .collect()
            },
        )
        .track_scroll(&self.ws.panels.picker_list)
        .w_full()
        .h(s.px((self.panel_height() - 346.).max(76.)))
        .bg(color(s.p.sunken))
        .flex_shrink_0();
        b = b
            .child(list)
            .child(tr(if mode == Mode::Directory {
                "Folder path"
            } else {
                "File name or full path"
            }))
            .child(row().flex_shrink_0().child(if p.pending || p.raw {
                label(&p.filename)
            } else {
                self.field(Input::Path, &p.filename, 4096)
            }));
        if let Some(dest) = p.destination() {
            let full = dest.to_string_lossy();
            b = b.child(hint(
                row().id("picker-target").child(
                    label(settings::middle(
                        &full,
                        ((self.panel_width() - 60.) / 8.) as usize,
                    ))
                    .font_family(mono()),
                ),
                s,
                full.into_owned(),
            ));
        } else {
            b = b.child(self.warning(tr(
                "Press Enter to open the path or Escape to cancel navigation.",
            )))
        }
        if let Some(error) = &p.error {
            b = b.child(self.warning(tr(error)))
        }
        self.frame(
            tr(title),
            b,
            self.line()
                .child(self.btn("Cancel", true, Event::Respond(Response::Cancel)))
                .child(self.primary(
                    if mode != Mode::Directory && p.folder_selected() {
                        "Open"
                    } else if mode == Mode::Directory {
                        "Use this folder"
                    } else if mode.saving() {
                        "Save"
                    } else {
                        "Open"
                    },
                    !p.pending
                        && p.destination().is_some()
                        && (mode == Mode::Directory
                            || p.folder_selected()
                            || !p.filename.trim().is_empty()),
                    Event::Picker(Op::Submit),
                )),
        )
    }
}
