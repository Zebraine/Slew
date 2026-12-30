//! Resolution and document framing are independent of this page's layout.
use super::*;
use slew_app::dialogs::{ExportPreview, preview::Preset};
use slew_render::export::BackgroundMode;

fn choice(s: &State, t: Theme, key: &str, name: &str, op: Z, selected: bool) -> El {
    let enabled = s.panels.enabled(&E::Preview(op));
    if enabled {
        s.panels.ring.register(key, &E::Preview(op));
    }
    button(t, tr(name), selected)
        .key(key)
        .checked(selected)
        .on_press(move |s: &mut State, tx: &mut rune::Tx| s.preview_op(op, tx.mods().shift))
        .unavailable(t, !enabled)
}

fn check(s: &State, t: Theme, key: &str, name: &str, op: Z, checked: bool) -> El {
    let enabled = s.panels.enabled(&E::Preview(op));
    if enabled {
        s.panels.ring.register(key, &E::Preview(op));
    }
    labeled_checkbox(t, checked, tr(name), key, move |s| s.preview_op(op, false))
        .unavailable(t, !enabled)
}

fn viewport(s: &State, t: Theme) -> El {
    let viewport = E::Preview(Z::Viewport);
    if s.panels.enabled(&viewport) {
        s.panels.ring.register("preview", &viewport);
    }
    let canvas = rune::effect(crate::PREVIEW_SLOT)
        .key("preview")
        .label(tr("Export preview"))
        .help(tr("Drag to pan. Use + or − to zoom and F to fit."))
        .focusable(true)
        .focus_ring(2., 1., t.focus)
        .on_focus_change(|s: &mut State, focused, _| {
            let viewport = Some(Stop::Preview(Z::Viewport));
            if focused {
                s.panels.ring.active = viewport;
            } else if s.panels.ring.active == viewport {
                s.panels.ring.active = None;
            }
        })
        .w_full()
        .min_h(0.)
        .grow(1.)
        .hit()
        .cursor(Cursor::Grab)
        .pointer_buttons([PointerButton::Middle])
        .on_drag(|s: &mut State, d, tx| {
            if d.cancelled() {
                s.panels.pan = None;
                return;
            }
            let at = PointF::new(d.x, d.y);
            let b = if tx.button() == PointerButton::Middle {
                B::Middle
            } else {
                B::Left
            };
            match d.phase {
                Phase::Down => {
                    tx.focus("preview", true);
                    s.panels.start_preview_pan(b, at);
                }
                Phase::Move => {
                    s.panels.move_preview_pan(at);
                }
                Phase::Up => {
                    s.panels.release_preview_pan(b, at);
                }
            }
        })
        .on_magnify(|s: &mut State, e, _| {
            s.panels.preview_zoom(
                PointF::new(e.x, e.y),
                slew_editor::geometry::ZoomEvent::Pinch(1. + e.delta),
                s.m.settings.invert_wheel_zoom,
            )
        })
        .on_wheel(|s: &mut State, w, _| {
            s.panels.preview_zoom(
                PointF::new(w.x, w.y),
                input::scroll(
                    w.ticks
                        .map_or(ScrollDelta::Pixels(w.dy), ScrollDelta::Lines),
                ),
                s.m.settings.invert_wheel_zoom,
            )
        });
    col()
        .key("previewMatte")
        .min_h(0.)
        .grow(1.)
        .padding(8.)
        .radius(7.)
        .fill(t.bg.mix(t.text_secondary, 0.15))
        .child(canvas)
}

fn workspace(s: &State, t: Theme, v: &ExportPreview) -> El {
    let framing = line()
        .child(choice(s, t, "match", "Match view", Z::MatchView, false))
        .child(choice(s, t, "fit", "Fit all", Z::FitAll, false));
    let zoom = line()
        .child(choice(s, t, "out", "−", Z::Zoom(false), false))
        .child(
            input(
                s,
                t,
                I::FramingZoom,
                &v.zoom,
                "previewZoom",
                92. * t.scale.max(1.),
            )
            .unavailable(t, v.encoding()),
        )
        .child(label(t, "%"))
        .child(choice(s, t, "in", "+", Z::Zoom(true), false));
    let tools = line()
        .key("previewTools")
        .flex_wrap()
        .child(framing)
        .child(zoom);
    stack()
        .key("previewWorkspace")
        .min_w(0.)
        .min_h(0.)
        .grow(1.)
        .child(tools)
        .child(viewport(s, t))
}

fn resolution(s: &State, t: Theme, v: &ExportPreview) -> El {
    let draft = &v.resolution;
    let field_width = (86. * t.scale).clamp(80., 105.);
    let mut body = stack()
        .child(label(t, tr("Output resolution")).font(t.font(type_::TITLE)))
        .child(
            line()
                .key("outputSize")
                .flex_wrap()
                .child(
                    input(s, t, I::Width, &draft.width_text, "width", field_width)
                        .unavailable(t, v.encoding()),
                )
                .child(label(t, "×"))
                .child(
                    input(s, t, I::Height, &draft.height_text, "height", field_width)
                        .unavailable(t, v.encoding()),
                )
                .child(label(t, "px")),
        )
        .child(check(
            s,
            t,
            "aspectLock",
            "Lock aspect ratio",
            Z::AspectLock,
            draft.locked,
        ));
    if let Err(error) = draft.size() {
        body = body.child(
            label(t, error.message())
                .key("previewError")
                .color(t.danger)
                .wrap(),
        );
    }
    if draft.safe_size().is_some() {
        body = body.child(line().key("safeSizeRow").child(choice(
            s,
            t,
            "safeSize",
            "Use largest safe size",
            Z::UseLargestSafeSize,
            false,
        )));
    }
    let selected = draft.preset();
    let mut presets = line().key("presets").flex_wrap();
    for (key, preset) in ["hd720", "fullHd", "qhd", "uhd4k"]
        .into_iter()
        .zip(Preset::ALL)
    {
        let (w, h) = preset.dimensions();
        presets = presets.child(choice(
            s,
            t,
            key,
            &format!("{w} × {h}"),
            Z::Preset(preset),
            Some(preset) == selected,
        ));
    }
    dialog::card(t, "resolution", body.child(presets))
}

fn background(s: &State, t: Theme, v: &ExportPreview) -> El {
    let transparent = v.policy.background == BackgroundMode::Transparent;
    let body = stack()
        .child(label(t, tr("Background")).font(t.font(type_::TITLE)))
        .child(
            line()
                .flex_wrap()
                .child(choice(
                    s,
                    t,
                    "canvasBackground",
                    "Canvas",
                    Z::Background(BackgroundMode::Canvas),
                    !transparent,
                ))
                .child(choice(
                    s,
                    t,
                    "transparent",
                    "Transparent",
                    Z::Background(BackgroundMode::Transparent),
                    transparent,
                )),
        )
        .child(check(
            s,
            t,
            "grid",
            "Show grid",
            Z::Grid,
            v.policy.show_grid,
        ));
    dialog::card(t, "background", body)
}

fn inspector(s: &State, t: Theme, v: &ExportPreview) -> El {
    col()
        .key("imageOptions")
        .min_h(0.)
        .min_w(0.)
        .scroll(ScrollSpec::default())
        .gap(12.)
        .child(resolution(s, t, v))
        .child(background(s, t, v))
}

pub(super) fn spec(s: &State, t: Theme, v: &ExportPreview, window: [f32; 2]) -> DialogSpec {
    let width = SizeClass::Wide.layout(t, window).inner_width;
    let right = (300. * t.scale).clamp(280., 310.);
    let body = if width < 420. * t.scale.max(1.) + right + 16. {
        let tabs = line()
            .key("imageTabs")
            .child(choice(
                s,
                t,
                "previewTab",
                "Preview",
                Z::Options(false),
                !v.options,
            ))
            .child(choice(
                s,
                t,
                "optionsTab",
                "Options",
                Z::Options(true),
                v.options,
            ));
        stack().child(tabs).child(if v.options {
            inspector(s, t, v).grow(1.)
        } else {
            workspace(s, t, v)
        })
    } else {
        row()
            .gap(16.)
            .child(workspace(s, t, v))
            .child(inspector(s, t, v).w(right))
    };
    let leading = if v.encoding() {
        label(t, tr("Exporting…")).color(t.text_secondary)
    } else if let Some(error) = v.message() {
        label(t, error.clone()).color(t.danger).help(error)
    } else {
        label(
            t,
            format!(
                "{} × {} px",
                v.resolution.width_text, v.resolution.height_text
            ),
        )
        .color(t.text_secondary)
    };
    let mut actions = footer(
        vec![],
        panel_command("Export…", "capture", E::Preview(Z::ChoosePath)),
    );
    actions.leading = Some(leading.key("dimensions").truncate());
    page(
        "imagePreview",
        SizeClass::Wide,
        "Export image",
        Body::Panes(body.key("imagePreview")),
        Some(actions),
    )
}
