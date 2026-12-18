use super::*;
use crate::{CanvasModel, SimulationView};
use gpui::{
    Entity, EntityId, StyledText, TestAppContext, TextLayout, VisualTestContext, point, size,
};
use std::time::Duration;

// Keep handles to the layouts GPUI actually paints. Re-measuring the strings
// here would miss a min-content sizing probe being used for the final paint.
struct Painted {
    id: EntityId,
    title: TextLayout,
    chord: Option<TextLayout>,
    detail: Option<TextLayout>,
}
impl gpui::Global for Painted {}

pub(in crate::widgets) fn capture(
    cx: &mut Context<Hint>,
    title: &StyledText,
    chord: Option<&StyledText>,
    detail: Option<&StyledText>,
) {
    let id = cx.entity_id();
    cx.set_global(Painted {
        id,
        title: title.layout().clone(),
        chord: chord.map(|t| t.layout().clone()),
        detail: detail.map(|t| t.layout().clone()),
    });
}

fn visible(ui: &mut VisualTestContext) -> (EntityId, String) {
    let frame = ui
        .debug_bounds("tooltip")
        .expect("tooltip visible")
        .inset(px(1.));
    ui.update(|_, cx| {
        let tip = cx.global::<Painted>();
        let mut blocks = vec![];
        for text in [Some(&tip.title), tip.chord.as_ref(), tip.detail.as_ref()]
            .into_iter()
            .flatten()
        {
            let b = text.bounds();
            assert!(
                frame.contains(&b.origin) && frame.contains(&b.bottom_right()),
                "{frame:?} {b:?}"
            );
            assert!(blocks.iter().all(|other| !b.intersects(other)));
            blocks.push(b);
            let mut bottom = b.top();
            for line in text.line_layouts() {
                let mut start = px(0.);
                let ends = line
                    .wrap_boundaries()
                    .iter()
                    .map(|at| line.runs()[at.run_ix].glyphs[at.glyph_ix].position.x);
                for end in ends.chain([line.unwrapped_layout.width]) {
                    assert!(
                        end - start <= b.size.width + px(1.),
                        "{b:?} {start:?} {end:?}"
                    );
                    assert!(b.left() + end - start <= frame.right(), "{b:?} {frame:?}");
                    bottom += text.line_height();
                    start = end;
                }
            }
            assert!(
                bottom <= b.bottom() + px(1.) && bottom <= frame.bottom(),
                "{bottom:?} {b:?} {frame:?}"
            );
        }
        (tip.id, tip.title.text())
    })
}

fn hover(ui: &mut VisualTestContext, at: Point<Pixels>) {
    ui.simulate_mouse_move(at, None, Default::default());
    ui.executor().advance_clock(Duration::from_millis(510));
    ui.run_until_parked();
}

struct Target<F>(F);
impl<F: Fn(ControlDiv) -> ControlDiv + 'static> Render for Target<F> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        (self.0)(div().id("target").size_full())
    }
}

#[test]
fn minimum_content_tooltips_contain_each_painted_line() {
    #[cfg(target_os = "linux")]
    let mut app = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        gpui_platform_linux::current_platform(true).text_system(),
    );
    #[cfg(not(target_os = "linux"))]
    let mut app = TestAppContext::single();
    let long = "This long title must wrap before the shortcut without pushing it beyond the border";
    let detail = "Successful clock ticks per second, measured over about one second.";
    let chinese = "界面帧率和实际时钟频率在仿真运行期间显示每秒成功的时钟滴答数。";
    let telemetry = "UI: 120.0 FPS\nTarget: 128 Hz\nActual: 127.8 Hz";
    let binary = "0xDEADBEEF · 32 bit\n0b11011110101011011011111011101111";
    let path = "/projects/a_very_long_unbroken_project_name_with_no_spaces_in_it.lrs";
    for (scale, width, title, detail, chord, mono) in [
        (0.75, 800., "Run", "", "", false),
        (
            1.,
            800.,
            "Advance one clock tick",
            "Manual clock\nTick",
            "Ctrl+T",
            false,
        ),
        (1.5, 800., long, detail, "Ctrl+Shift+T", false),
        (1.25, 420., chinese, "目标频率\n实际频率", "Ctrl+K", false),
        (1.1, 800., telemetry, "", "", false),
        (1.5, 260., binary, "", "", true),
        (0.9, 280., path, "", "", false),
    ] {
        let mut skin = Skin::new(&Settings::default());
        skin.scale = scale;
        let window = app.open_window(size(px(width), px(600.)), |_, _| {
            Target(move |button| {
                if mono {
                    value_hint(button, skin, title.into())
                } else {
                    tooltip(
                        button,
                        skin,
                        title.into(),
                        (!detail.is_empty()).then(|| detail.into()),
                        chord.into(),
                    )
                }
            })
        });
        let mut ui = VisualTestContext::from_window(window.into(), &app);
        ui.simulate_scale_factor_change(1.25);
        ui.run_until_parked();
        hover(&mut ui, point(px(8.), px(8.)));
        assert_eq!(visible(&mut ui).1, title);
        let b = ui.debug_bounds("tooltip").unwrap();
        assert!(b.size.width <= skin.px(360.) && b.right() <= px(width));
        ui.update(|_, cx| {
            let tip = cx.global::<Painted>();
            assert_eq!(
                tip.chord.as_ref().map(TextLayout::text).unwrap_or_default(),
                chord
            );
            assert_eq!(
                tip.detail
                    .as_ref()
                    .map(TextLayout::text)
                    .unwrap_or_default(),
                detail
            );
        });
    }
}

// Desktop snapshot deliveries redraw the host, without notifying the workspace
// or invalidating both cached views on every tick.
struct Host(Entity<GpuiWorkspace>);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

#[test]
fn live_chrome_keeps_hover_across_snapshot_and_rate_updates() {
    let mut app = TestAppContext::single();
    let window = app.open_window(size(px(1440.), px(820.)), |w, cx| {
        let model = cx.new(|_| CanvasModel::default());
        Host(cx.new(|cx| GpuiWorkspace::new(model, w, cx)))
    });
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    let deliver = |ui: &mut VisualTestContext, rate: u32| {
        window
            .update(ui, |host, _, cx| {
                let model = host.0.read(cx).model.clone();
                model.update(cx, |m, _| {
                    m.set_simulation(SimulationView {
                        enabled: true,
                        automatic_ticks: true,
                        has_clocks: true,
                        tick_hz: 128,
                        actual_tick_hz: rate.into(),
                        frames_per_second: Some(f64::from(rate + 10)),
                        ..Default::default()
                    })
                });
                cx.notify();
            })
            .unwrap();
        ui.run_until_parked();
    };
    deliver(&mut ui, 100);
    for selector in ["telemetry", "toolbar-status", "Main circuit"] {
        ui.simulate_mouse_move(point(px(800.), px(500.)), None, Default::default());
        deliver(&mut ui, 100);
        deliver(&mut ui, 100);
        assert!(ui.debug_bounds("tooltip").is_none());
        let position = ui.debug_bounds(selector).unwrap().center();
        hover(&mut ui, position);
        let initial = visible(&mut ui).0;
        for (rate, elapsed) in [
            (100, 8333),
            (101, 991667),
            (101, 8333),
            (102, 991667),
            (102, 8333),
        ] {
            ui.executor().advance_clock(Duration::from_micros(elapsed));
            deliver(&mut ui, rate);
            let (id, title) = visible(&mut ui);
            assert_eq!(id, initial, "{selector}");
            match selector {
                "telemetry" => {
                    assert!(
                        title.contains(&format!("UI: {}.0 FPS", rate + 10)),
                        "{title}"
                    );
                    assert!(title.contains(&format!("Actual: {rate}.0 Hz")), "{title}");
                }
                "toolbar-status" => assert_eq!(title, "Running"),
                _ => assert_eq!(title, "Double-click to edit this circuit."),
            }
        }
        assert!(ui.debug_bounds("UI: 112.0 FPS").is_some());
        assert!(ui.debug_bounds("Actual: 102.0 Hz").is_some());
        if selector == "toolbar-status" {
            window
                .update(&mut ui, |host, _, cx| {
                    let model = host.0.read(cx).model.clone();
                    model.update(cx, |m, _| m.editor.simulation.view.pending = 1);
                    cx.notify();
                })
                .unwrap();
            ui.run_until_parked();
            assert_eq!(visible(&mut ui), (initial, "Running · 1 pending".into()));
        }
    }
}
