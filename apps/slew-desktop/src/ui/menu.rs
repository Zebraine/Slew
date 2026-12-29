use super::*;
use crate::popup::{MenuLevel, Popup, row_key};
use menus::Trigger;
use rune::{Align, Side};

const PANEL_PADDING: f32 = 5.;
const PANEL_BORDER: f32 = 1.;
const ROW_PADDING: f32 = 7.;
const GAP: f32 = 6.;

pub(super) fn stack(p: &Popup, t: Theme, w: f32, h: f32, reduced: bool) -> El {
    let top = if p.bar().is_some() { t.menu } else { 0. };
    let width = 286_f32.min(w - 16.);
    let row_width = width - 2. * (PANEL_PADDING + PANEL_BORDER);
    let scrim = el()
        .key("scrim")
        .absolute(0., top)
        .size(w, h - top)
        .preserve_focus_on_press(true)
        .on_background_press(State::dismiss)
        .on_secondary_press(|s: &mut State, _, _| s.dismiss());
    let mut root = el().absolute(0., 0.).size(w, h).child(scrim);
    let mut path = format!("{:?}", p.trigger);
    for (depth, level) in p.levels.iter().enumerate() {
        let mut panel = col()
            .key(if depth == 0 {
                "popup".to_owned()
            } else {
                format!("popup{depth}")
            })
            .w(width)
            .max_h(h - 16.)
            .padding(PANEL_PADDING)
            .fill(t.card)
            .radius(7.)
            .border(PANEL_BORDER, t.card_border)
            .shadow(8., 20., t.shadow)
            .hit()
            .preserve_focus_on_press(true);
        panel = if depth > 0 {
            let parent = p.levels[depth - 1].cursor.unwrap();
            path.push_str(&format!("-{parent}"));
            panel.anchored_fit(row_key(depth - 1, parent), Side::Right, Align::Start, 2.)
        } else {
            match p.trigger {
                Some(Trigger::Bar(i)) => {
                    panel.anchored_fit(format!("menu{i}"), Side::Bottom, Align::Start, 3.)
                }
                Some(Trigger::Tools) => {
                    panel.anchored_fit("toolsMenu", Side::Bottom, Align::Start, 3.)
                }
                Some(Trigger::Simulation | Trigger::Rate) => {
                    panel.anchored_fit("simulationMenu", Side::Bottom, Align::End, 3.)
                }
                Some(Trigger::Setting(i)) => {
                    panel.anchored_fit(format!("settingChoice{i}"), Side::Bottom, Align::End, 3.)
                }
                Some(Trigger::Property(slot)) => {
                    panel.anchored_fit(format!("choice{slot}"), Side::Bottom, Align::End, 3.)
                }
                Some(Trigger::Status) => panel.anchored_fit("status", Side::Top, Align::Start, 3.),
                _ => panel.anchored_rect_fit(
                    [p.at[0], p.at[1], 0., 0.],
                    Side::Bottom,
                    Align::Start,
                    1.,
                ),
            }
        };
        if depth == 0
            && matches!(p.trigger, Some(Trigger::Setting(_) | Trigger::Property(_)))
            && level.items.len() > 12
        {
            let selected = level
                .cursor
                .or_else(|| level.items.iter().position(|item| item.checked));
            let list = panels::virtual_list(
                t,
                "menuChoices",
                "menuRow-0-",
                level.items.len(),
                selected,
                Some((h - 32.).min(12. * (t.row + 5.))),
                move |s, index| {
                    let Some(level) = s.popup.as_ref().and_then(|popup| popup.levels.first())
                    else {
                        return el();
                    };
                    menu_row(t, level, depth, index, reduced, row_width)
                },
            );
            root = root.child(panel.child(list));
            continue;
        }
        let mut list = col()
            .key(format!("menuScroll-{path}"))
            .min_h(0.)
            .shrink()
            .scroll(ScrollSpec::default())
            .on_scroll_offset_state(move |s: &mut State, pos, tx| {
                if let Some(l) = s.popup.as_mut().and_then(|p| p.levels.get_mut(depth)) {
                    l.scroll = pos.offset[1];
                }
                tx.live_only();
            });
        for index in 0..level.items.len() {
            list = list.child(menu_row(t, level, depth, index, reduced, row_width));
        }
        root = root.child(panel.child(list));
    }
    root
}

fn recent_row(t: Theme, row: El, path: &str, width: f32) -> El {
    let measure = |s: &str| rune::text::measure(s, &[], t.font(type_::LABEL), None).0;
    let (name, directory) = menus::recent_label(path, width, measure);
    let row = row
        .help(path)
        .child(label(t, name).key("name").max_w(width).truncate());
    if let Some(dir) = directory
        && measure(name) + GAP < width
    {
        row.child(
            label(t, dir)
                .key("directory")
                .color(t.text_secondary)
                .grow(1.)
                .min_w(0.)
                .shrink()
                .truncate(),
        )
    } else {
        row
    }
}

fn menu_row(
    t: Theme,
    level: &MenuLevel,
    depth: usize,
    index: usize,
    reduced: bool,
    width: f32,
) -> El {
    let Some(i) = level.items.get(index) else {
        return el();
    };
    let current = level.cursor == Some(index);
    let mut line = if i.label.is_empty() {
        col()
            .min_h(9.)
            .py(4.)
            .child(el().key("divider").h(1.).fill(t.separator))
    } else {
        let check_width = 20. * t.scale;
        let check = if matches!(
            i.action,
            Action::Grid | Action::Command(slew_editor::shortcuts::Command::AutomaticTicks)
        ) {
            checkbox(t, i.checked, &i.label).inert()
        } else {
            label(t, if i.checked { "✓" } else { "" })
                .w(check_width)
                .color(t.accent_text)
        };
        let mut r = row()
            .center_y()
            .px(ROW_PADDING)
            .h(t.row + 1.)
            .min_h(t.row + 1.)
            .radius(4.)
            .gap(GAP)
            .label(i.label.clone())
            .child(check.key("check"));
        if matches!(
            i.action,
            Action::File(slew_editor::FileAction::OpenRecent(_))
        ) {
            let available = (width - 2. * ROW_PADDING - check_width - GAP).max(0.);
            r = recent_row(t, r, &i.label, available);
        } else {
            r = r
                .child(
                    label(t, i.label.clone())
                        .key("name")
                        .color(if current { t.accent_text } else { t.text })
                        .grow(1.)
                        .min_w(0.)
                        .shrink()
                        .truncate(),
                )
                .child(label(t, i.hint.clone()).key("chord").color(if current {
                    t.accent_text
                } else {
                    t.text_secondary
                }));
        }
        if matches!(i.action, Action::Popup(_)) {
            r = r.child(label(t, "▸").key("chevron"));
        }
        if current {
            r = r.fill(t.selected)
        }
        if i.enabled {
            r = r
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.menu_row(depth, index, true);
                    if s.popup.is_none() {
                        tx.blur()
                    }
                });
        } else {
            r = r.unavailable(t, true)
        }
        r
    };
    line = line
        .key(row_key(depth, index))
        .preserve_focus_on_press(true)
        .hit()
        .on_pointer_move_local(move |s: &mut State, _, tx| s.hover_menu(depth, index, reduced, tx));
    line
}
