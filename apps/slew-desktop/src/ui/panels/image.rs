//! Resolution and document framing are independent of this page's layout.
use super::*;
use slew_app::dialogs::{
    ExportPreview,
    preview::{FrameMode, Preset},
};
use slew_editor::tf;
use slew_render::export::{BackgroundMode, DetailPolicy, StateProjection};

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

fn workspace(s: &State, t: Theme, v: &ExportPreview, narrow: bool) -> El {
    let framing = line()
        .child(choice(
            s,
            t,
            "match",
            "Match view",
            Z::FrameMode(FrameMode::Match),
            v.mode == FrameMode::Match,
        ))
        .child(choice(
            s,
            t,
            "fit",
            "Fit all",
            Z::FrameMode(FrameMode::Fit),
            v.mode == FrameMode::Fit,
        ));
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
            .unavailable(t, v.encoding() || v.inspecting()),
        )
        .child(label(t, "%"))
        .child(choice(s, t, "in", "+", Z::Zoom(true), false));
    let tools = line()
        .key("previewTools")
        .flex_wrap()
        .child(framing)
        .child(zoom);
    let mut body = stack()
        .key("previewWorkspace")
        .min_w(0.)
        .min_h(0.)
        .grow(1.)
        .child(tools)
        .child(viewport(s, t));
    let mut strip = line().flex_wrap().key("previewStrip").child(choice(
        s,
        t,
        "inspect",
        "Inspect 1:1",
        Z::Inspect,
        v.inspecting(),
    ));
    if !v.inspecting() && v.fit_percent() > 0. {
        let fit = v.fit_percent();
        let value = if fit < 1. {
            format!("{fit:.2}")
        } else {
            format!("{fit:.0}")
        };
        strip = strip.child(
            label(t, tf!("Preview fit {}%", value))
                .key("fitPercent")
                .color(t.text_secondary),
        );
    }
    if !v.ready() && v.display().is_some() {
        strip = strip.child(
            label(
                t,
                tr(if v.validate().is_err() {
                    "Stale preview"
                } else {
                    "Updating…"
                }),
            )
            .key("stale")
            .color(t.text_secondary),
        );
    }
    if narrow && let Some(error) = v.message() {
        body = body.child(
            label(t, error)
                .key("previewError")
                .color(t.danger)
                .truncate(),
        );
    }
    body.child(strip)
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
    if let Some(error) = v.message() {
        body = body.child(label(t, error).key("previewError").color(t.danger).wrap());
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
    if let (Ok(size), Some(frame)) = (draft.size(), v.frame()) {
        let (w, h) = size.dimensions();
        let mp = format!("{:.2}", f64::from(w * h) / 1e6);
        let density = frame.zoom() * frame.density();
        let px = if density < 0.01 {
            format!("{density:.2e}")
        } else {
            format!("{density:.2}")
        };
        body = body.child(
            label(t, tf!("{} MP · {} px per world unit", mp, px))
                .key("density")
                .color(t.text_secondary)
                .wrap(),
        );
    }
    let mut presets = line().key("presets").flex_wrap();
    for (key, name, preset) in [
        ("canvasPixels", "Match canvas pixels", Preset::Canvas),
        ("custom", "Custom", Preset::Custom),
        ("edge1024", "1024 px", Preset::LongEdge(1024)),
        ("edge2048", "2048 px", Preset::LongEdge(2048)),
        ("edge4096", "4096 px", Preset::LongEdge(4096)),
        ("hd", "1920 × 1080", Preset::Hd),
        ("uhd", "3840 × 2160", Preset::UltraHd),
    ] {
        presets = presets.child(choice(
            s,
            t,
            key,
            name,
            Z::Preset(preset),
            preset == draft.preset,
        ));
    }
    dialog::card(
        t,
        "resolution",
        body.child(section(t, tr("Presets")).key("presetHeading"))
            .child(presets),
    )
}

fn appearance(s: &State, t: Theme, v: &ExportPreview) -> El {
    let p = v.policy;
    let framing = match v.mode {
        FrameMode::Match => "Match · Contain",
        FrameMode::Fit => "Fit · Contain",
        FrameMode::Custom => "Custom · Contain",
    };
    let transparent = p.background == BackgroundMode::Transparent;
    let full = p.detail == DetailPolicy::Full;
    let mut body = stack()
        .child(
            label(t, tr("Framing & appearance"))
                .font(t.font(type_::TITLE))
                .wrap(),
        )
        .child(
            label(t, tr(framing))
                .key("framing")
                .color(t.text_secondary)
                .help(tr("Changing the aspect ratio reveals more of the circuit.")),
        )
        .child(section(t, tr("Background")))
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
        .child(
            line()
                .flex_wrap()
                .gap(12.)
                .child(check(s, t, "grid", "Show grid", Z::Grid, p.show_grid))
                .child(check(
                    s,
                    t,
                    "origin",
                    "Show origin",
                    Z::Origin,
                    p.show_origin,
                )),
        )
        .child(section(t, tr("Detail")))
        .child(
            line()
                .flex_wrap()
                .child(choice(
                    s,
                    t,
                    "matchDetail",
                    "Match",
                    Z::Detail(false),
                    !full,
                ))
                .child(choice(s, t, "fullDetail", "Full", Z::Detail(true), full)),
        )
        .child(
            check(
                s,
                t,
                "clean",
                "Clean output",
                Z::CleanOutput,
                !p.include_selection,
            )
            .help(tr("Hide selection, keyboard focus and appearance guides.")),
        );
    if !v.appearance() {
        let captured = p.state == StateProjection::Captured;
        body = body.child(section(t, tr("State"))).child(
            line()
                .flex_wrap()
                .child(choice(
                    s,
                    t,
                    "captured",
                    "Captured",
                    Z::StateMode(StateProjection::Captured),
                    captured,
                ))
                .child(choice(
                    s,
                    t,
                    "stateOff",
                    "Off",
                    Z::StateMode(StateProjection::Neutral),
                    !captured,
                )),
        );
        if captured {
            body = body.child(
                line()
                    .key("capturedTick")
                    .flex_wrap()
                    .child(label(t, tf!("Tick {}", v.tick)).key("tick"))
                    .child(choice(s, t, "refresh", "Refresh", Z::Refresh, false)),
            );
        }
    }
    dialog::card(t, "appearanceOptions", body)
}

fn inspector(s: &State, t: Theme, v: &ExportPreview) -> El {
    col()
        .key("imageOptions")
        .min_h(0.)
        .min_w(0.)
        .scroll(ScrollSpec::default())
        .gap(12.)
        .child(resolution(s, t, v))
        .child(appearance(s, t, v))
}

pub(super) fn spec(s: &State, t: Theme, v: &ExportPreview, window: [f32; 2]) -> DialogSpec {
    let width = SizeClass::Wide.layout(t, window).inner_width;
    let right = (320. * t.scale).clamp(280., 340.);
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
            workspace(s, t, v, true)
        })
    } else {
        row()
            .gap(16.)
            .child(workspace(s, t, v, false))
            .child(inspector(s, t, v).w(right))
    };
    let status = tr(if v.message().is_some() {
        "Check options"
    } else if v.ready() {
        "Ready"
    } else {
        "Updating…"
    });
    let text = match v.resolution.size() {
        Ok(size) => {
            let (w, h) = size.dimensions();
            format!("{w} × {h} px · {status}")
        }
        Err(_) => status.to_owned(),
    };
    let mut actions = footer(
        vec![],
        panel_command("Export…", "capture", E::Preview(Z::ChoosePath)),
    );
    actions.leading = Some(label(t, text).key("dimensions").truncate().color(
        if v.message().is_some() {
            t.danger
        } else {
            t.text_secondary
        },
    ));
    page(
        "imagePreview",
        SizeClass::Wide,
        "Export image",
        Body::Panes(body.key("imagePreview")),
        Some(actions),
    )
}
