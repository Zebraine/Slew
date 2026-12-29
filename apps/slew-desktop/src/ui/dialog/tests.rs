use super::*;
use rune::{Env, Runtime};

fn prompt(s: &State, cx: &mut Cx<State>) -> El {
    cx.reduced_motion(true);
    let t = chrome(s);
    let (w, h) = cx.window_size();
    let content = col()
        .child(
            row()
                .key("grid")
                .child(tile_choice(t, "A", false, 3).key("tile")),
        )
        .child(
            el().key("document")
                .h(if s.m.settings.show_grid { 900. } else { 30. }),
        );
    let action = |id: &str, name: &str, tone| Control {
        id: id.into(),
        label: name.into(),
        action: Action::Close,
        enabled: true,
        tone,
    };
    shell(
        el().size(w, h),
        t,
        [w, h],
        DialogSpec {
            key: "prompt",
            size: SizeClass::Compact,
            title: "Review changes".into(),
            dismiss: DismissIntent {
                on_press: State::dismiss,
                help: "Close".into(),
            },
            header_tools: Some((212., el().key("tools").h(t.row))),
            body: Body::Scroll(content),
            footer: Some(Footer {
                leading: Some(label(t, "Changes pending").key("status")),
                secondary: vec![action("cancel", "Cancel", Tone::Secondary)],
                primary: Some(action("apply", "Apply changes", Tone::Primary)),
            }),
        },
    )
}

#[test]
fn compact_dialog_reserves_header_and_footer_before_scrolling() {
    let mut rt = Runtime::new(
        State::new(None, None),
        prompt,
        (1280., 800.),
        Env::new(false, 1.),
    );
    let t = chrome(&rt.state);
    for (size, cap) in [
        (SizeClass::Wide, [1120., 760.]),
        (SizeClass::Libraries, [960., 700.]),
    ] {
        let layout = size.layout(t, [1280., 800.]);
        assert_eq!([layout.width, layout.height], cap);
    }
    rt.frame(0.05);
    let rect = |rt: &Runtime<State>, key: &str| rt.presented(key).unwrap().0;
    assert_eq!(rect(&rt, "dialog"), [380., 190., 520., 420.]);
    assert!(rect(&rt, "tile")[2] <= rect(&rt, "grid")[2] / 3. + 1.);
    assert!(rect(&rt, "tools")[1] < rect(&rt, "headerRule")[1]);
    let [x, _, width, _] = rect(&rt, "footer");
    let [right, _, primary, _] = rect(&rt, "apply");
    assert_eq!(rect(&rt, "status")[0], x);
    assert!(rect(&rt, "cancel")[0] < right);
    assert_eq!(right + primary, x + width);
    rt.update(|s, _| s.m.settings.show_grid = false);
    rt.frame(0.05);
    assert!(rect(&rt, "dialog")[3] < 420.);

    rt.update(|s, _| {
        s.m.settings.show_grid = true;
        s.m.settings.ui_scale = slew_editor::UiScale::P150;
    });
    rt.set_viewport((290., 480.), 1.);
    rt.frame(0.05);
    let [left, top, width, height] = rect(&rt, "dialog");
    let [_, y, _, h] = rect(&rt, "prompt");
    let [_, tools, _, th] = rect(&rt, "tools");
    let [_, rule, _, _] = rect(&rt, "headerRule");
    assert!(rule < tools && tools + th < y && h > 0.);
    assert!(rect(&rt, "dismiss")[1] < rule);
    let footer = rect(&rt, "footer");
    assert!(y + h < footer[1] && footer[1] + footer[3] <= top + height);
    for key in ["cancel", "apply", "status", "dismiss"] {
        let [x, _, w, _] = rect(&rt, key);
        assert!(x >= left && x + w <= left + width, "{key}");
    }
    assert!(rect(&rt, "apply")[1] > rect(&rt, "cancel")[1]);
    let before = rect(&rt, "document");
    rt.update(|_, tx| tx.scroll_to_instant("prompt", 0., 80.));
    rt.frame(0.05);
    assert!(rect(&rt, "document")[1] < before[1]);
    assert_eq!(rect(&rt, "footer"), footer);
    assert_eq!(rect(&rt, "headerRule")[1], rule);
}
