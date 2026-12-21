use super::*;
use crate::popup::{Popup, row_key};
use menus::Trigger;
use rune::{Align, Side};

pub(super) fn stack(p: &Popup, t: Theme, w: f32, h: f32, reduced: bool) -> El {
    let top = if p.bar().is_some() { t.menu } else { 0. };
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
            .w(286_f32.min(w - 16.))
            .max_h(h - 16.)
            .padding(5.)
            .fill(t.card)
            .radius(7.)
            .border(1., t.card_border)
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
                (h - 32.).min(12. * (t.row + 5.)),
                move |s, index| {
                    let Some(level) = s.popup.as_ref().and_then(|popup| popup.levels.first())
                    else {
                        return el();
                    };
                    let Some(item) = level.items.get(index) else {
                        return el();
                    };
                    menu_row(t, item, depth, index, level.cursor == Some(index), reduced)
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
        for (index, i) in level.items.iter().enumerate() {
            let line = menu_row(t, i, depth, index, level.cursor == Some(index), reduced);
            list = list.child(line);
        }
        root = root.child(panel.child(list));
    }
    root
}

fn menu_row(t: Theme, i: &Item, depth: usize, index: usize, current: bool, reduced: bool) -> El {
    let mut line = if i.label.is_empty() {
        col()
            .min_h(9.)
            .py(4.)
            .child(el().key("divider").h(1.).fill(t.separator))
    } else {
        let check = if matches!(
            i.action,
            Action::Grid | Action::Command(slew_editor::shortcuts::Command::AutomaticTicks)
        ) {
            checkbox(t, i.checked, &i.label).inert()
        } else {
            label(t, if i.checked { "✓" } else { "" })
                .w(20. * t.scale)
                .color(t.accent_text)
        };
        let mut r = row()
            .center_y()
            .px(7.)
            .h(t.row + 1.)
            .min_h(t.row + 1.)
            .radius(4.)
            .gap(6.)
            .label(i.label.clone())
            .child(check.key("check"))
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
