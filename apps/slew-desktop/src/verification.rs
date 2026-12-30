use super::*;
use rune::{
    Env, Ime, Key, KeyEvent, Mods, PointerButton, Runtime,
    render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer},
};
use slew_app::{
    inspector::{Control, Form, Row},
    workspace::{WorkspaceExt, Zoom},
};
use slew_editor::{Language, MaxFrameRate, ThemeMode, editor::Tool};
use std::{fs, time::Duration};

mod canvas;
mod chrome;
mod editing;
mod expanded;
mod retained;
mod scene;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Replay {
    #[default]
    Unretained,
    Cold,
    Initial,
    DeviceChanged,
    KeyChanged,
    Reused,
    NoPlan,
    ProjectionChanged,
    InkOrLayoutChanged,
    Patched,
}

#[derive(Debug, Default)]
pub(super) struct CanvasTrace {
    key: Option<CanvasKey>,
    changes: Vec<&'static str>,
    replay: Replay,
    projection_compatible: Option<bool>,
    pub(super) target: Option<slew_render::gpu_batch::RenderTarget>,
}

impl CanvasTrace {
    pub(super) fn start(
        old: Option<CanvasKey>,
        key: Option<CanvasKey>,
        compatible: bool,
        cold: bool,
    ) -> Self {
        let replay = match (old, key) {
            _ if cold => Replay::Cold,
            (_, None) => Replay::Unretained,
            (None, _) => Replay::Initial,
            _ if !compatible => Replay::DeviceChanged,
            (Some(a), Some(b)) if a == b => Replay::Reused,
            (Some(a), Some(b)) if a.stationary(b) => Replay::NoPlan,
            _ => Replay::KeyChanged,
        };
        Self {
            key,
            changes: old.zip(key).map(|(a, b)| a.changes(b)).unwrap_or_default(),
            replay,
            ..Default::default()
        }
    }

    pub(super) fn refresh(&mut self, has_plan: bool, accepted: bool) {
        if self.replay == Replay::NoPlan && has_plan {
            self.projection_compatible = Some(accepted);
            if !accepted {
                self.replay = Replay::ProjectionChanged;
            }
        }
    }

    pub(super) fn patch(&mut self, accepted: bool) {
        assert_eq!(self.projection_compatible, Some(true));
        self.replay = if accepted {
            Replay::Patched
        } else {
            Replay::InkOrLayoutChanged
        };
    }
}

impl CanvasPass {
    fn evidence(&self) -> String {
        let canvas = &self.gpu.as_ref().unwrap().2;
        format!(
            "{:?} cpu_patches={} gpu_rebinds={} binding_epochs={:?}",
            self.trace,
            self.cpu_patches,
            canvas.rebinds,
            canvas.binding_epochs()
        )
    }
}

struct ReferencePass {
    canvas: CanvasPass,
    off: Offscreen,
    wakes: std::sync::mpsc::Receiver<()>,
}

// On RADV we observed sporadic 4x4 blocks of the window clear colour in
// the bars even replaying identical, already-uploaded batches. Use a mipmapped
// allocation for both offscreen attachments. Only level zero is ever drawn
// or copied, at full resolution, with the usual full attachment clear.
fn paired_target(device: &rune_gpu::Device, width: u32, height: u32) -> Offscreen {
    use rune_gpu as gpu;
    let texture = device.create_texture(&gpu::TextureDescriptor {
        label: Some("paired window"),
        size: gpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 2,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&gpu::TextureViewDescriptor {
        mip_level_count: Some(1),
        ..Default::default()
    });
    let mut off = Offscreen::from_texture(texture).with_readback(device);
    off.view = view;
    off
}

#[derive(Debug, Default)]
struct Differences {
    count: usize,
    // Inclusive bounds in target pixels.
    bounds: Option<[u32; 4]>,
}

impl Differences {
    fn add(&mut self, x: u32, y: u32) {
        self.count += 1;
        let [l, t, r, b] = self.bounds.unwrap_or([x, y, x, y]);
        self.bounds = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
    }
}

struct TestWindow {
    rt: Runtime<State>,
    canvas: CanvasPass,
    reference_pass: Option<ReferencePass>,
    gpu: Gpu,
    ui: Renderer,
    off: Offscreen,
}
impl TestWindow {
    fn reset_comparison(&mut self) {
        self.canvas = CanvasPass::default();
        self.off = paired_target(&self.gpu.device, self.off.width, self.off.height);
    }

    fn evidence(&self) -> String {
        let s = &self.rt.state;
        let view = &s.m.editor.simulation.view;
        let footer: Vec<_> = self
            .rt
            .elements()
            .into_iter()
            .filter(|n| n.path.contains("/footer") && (n.key.is_some() || n.text.is_some()))
            .map(|n| (n.path, n.rect, n.text.or(n.label)))
            .collect();
        format!(
            "frame={} context={:?} document={} language={:?} revision={} ticks={} pending={} awaiting={} enabled={} automatic={} model={} viewport={:?} pointer={:?} hover={:?} footer={footer:?}\nprimary={}\nreference={}",
            s.frames,
            s.m.editor.session.context,
            s.m.document_revision(),
            s.m.language(),
            s.revision,
            view.ticks,
            view.pending,
            view.awaiting_snapshot,
            view.enabled,
            view.automatic_ticks,
            s.m.version,
            s.view,
            s.pointer.at,
            s.hover.tooltip,
            self.canvas.evidence(),
            self.reference_pass
                .as_ref()
                .map_or_else(|| "same target".into(), |p| p.canvas.evidence()),
        )
    }

    fn compare_pixels(&self, case: &str, fast: &image::RgbaImage, full: &image::RgbaImage) {
        if fast != full {
            assert_eq!(fast.dimensions(), full.dimensions());
            let scale = fast.height() as f32 / self.rt.viewport().1;
            let [left, top, w, h] = self.canvas.trace.target.map(|t| t.slot).unwrap_or_else(|| {
                // Partial chrome damage can skip the effect hook entirely.
                self.rt
                    .presented("canvas")
                    .unwrap()
                    .0
                    .map(|v| (v * scale).round() as u32)
            });
            let footer_top = self.rt.presented("footer").unwrap().0[1] * scale;
            let mut canvas = Differences::default();
            let mut footer = Differences::default();
            let mut chrome = Differences::default();
            let mut first = None;
            for (x, y, p) in fast.enumerate_pixels() {
                let q = full.get_pixel(x, y);
                if p != q {
                    first.get_or_insert((x, y, p, q));
                    if (left..left + w).contains(&x) && (top..top + h).contains(&y) {
                        canvas.add(x, y);
                    } else if y >= footer_top.round() as u32 {
                        footer.add(x, y);
                    } else {
                        chrome.add(x, y);
                    }
                }
            }
            panic!(
                "{case}: first={first:?} canvas={canvas:?} footer={footer:?} other_chrome={chrome:?}\n{}",
                self.evidence()
            );
        }
    }

    fn new(index: usize) -> Self {
        Self::open(example(index))
    }
    fn open(path: PathBuf) -> Self {
        let mut window = Self::with_state(State::new(Some(path.clone()), None));
        window.until(|s| {
            !s.session.loading()
                && !s.m.editor.simulation.view.awaiting_snapshot
                && s.doc.path.is_some()
        });
        assert_eq!(window.rt.state.doc.path, Some(path));
        assert_eq!(
            window.rt.state.m.editor.simulation.view.plugin_error_count,
            0
        );
        window
    }
    fn with_state(s: State) -> Self {
        let gpu =
            Gpu::try_with_features(Gpu::instance(), None, rune_gpu::Features::empty()).unwrap();
        gpu.device
            .on_uncaptured_error(std::sync::Arc::new(|err| panic!("{err:?}")));
        let mut rt = Runtime::new(
            s,
            ui::view,
            SIZE,
            Env {
                scale: 1.,
                system_dark: false,
            },
        );
        rt.enable_key_warnings();
        rt.set_paint_keep_strict(true);
        rt.hooks.on_key_capture = Some(State::capture);
        rt.poll = Some(State::poll);
        rt.on_key = Some(|s, e, tx| s.key(e, true, tx));
        rt.hooks.on_key_up_capture = Some(|s, e, tx| s.key(e, false, tx));
        rt.hooks.on_ime = Some(|s, e, _| s.composition(e));
        let mut ui = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        // The offscreen harness explicitly arms damage even on discrete GPUs.
        ui.set_retained_damage_policy(Default::default());
        ui.attach_text(&mut rt.text.atlas);
        let off = Offscreen::new(&gpu.device, SIZE.0 as u32, SIZE.1 as u32);
        Self {
            rt,
            canvas: CanvasPass::default(),
            reference_pass: None,
            gpu,
            ui,
            off,
        }
    }
    fn frame(&mut self, snap: Option<&str>) {
        self.frame_at_size(snap, (self.off.width, self.off.height))
    }
    fn frame_at_size(&mut self, snap: Option<&str>, size: (u32, u32)) {
        self.rt.frame(if snap.is_some() { 0.55 } else { 1. / 60. });
        self.draw(snap, size);
    }
    fn draw(&mut self, snap: Option<&str>, size: (u32, u32)) {
        let Self {
            rt,
            canvas,
            reference_pass,
            gpu,
            ui,
            off,
        } = self;
        assert!(
            rt.key_warnings().unwrap().is_empty(),
            "Rune identity diagnostics: {:?}",
            rt.key_warnings()
        );
        assert!(
            rt.stale_memo_reuses().is_empty(),
            "stale Rune memo: {:?}",
            rt.stale_memo_reuses()
        );
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut frame = Frame {
            device: &gpu.device,
            queue: &gpu.queue,
            encoder: &mut encoder,
            target: &off.view,
            format: OFFSCREEN_FORMAT,
            size,
            dt: 1. / 60.,
            update_ms: 0.,
            rt,
            ui,
        };
        if let Some(reference) = reference_pass {
            // Replay the prepared chrome in painter order. Both
            // targets use the same uploads and submission, but no scene,
            // batch, texture cache or canvas pixels cross between them.
            if (reference.off.width, reference.off.height) != size {
                reference.off = paired_target(&gpu.device, size.0, size.1);
            }
            let count = frame.rt.state.frames;
            let prepared = PreparedFrame::new(&mut frame);
            let outcome = canvas.draw_prepared(&mut frame, &prepared, &off.view);
            reference
                .canvas
                .draw_prepared(&mut frame, &prepared, &reference.off.view);
            assert!(reference.canvas.plan.is_none());
            canvas.complete(&mut frame, outcome);
            assert_eq!(frame.rt.state.frames, count + 1);
        } else {
            canvas.render(&mut frame);
        }
        if snap.is_some() {
            off.copy(&mut encoder);
        }
        ui.submit(&gpu.queue, encoder);
        if let Some(name) = snap {
            let pixels = off.read(&gpu.device);
            fs::create_dir_all("target/screenshots").unwrap();
            if std::env::var_os("SLEW_NO_TEST_IMAGES").is_none() {
                image::save_buffer(
                    format!("target/screenshots/{name}.png"),
                    &pixels,
                    off.width,
                    off.height,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            let nodes = rt.elements();
            fs::create_dir_all("target/trees").unwrap();
            let mut tree = String::new();
            for n in &nodes {
                tree += &format!(
                    "{} {:?} {} {:?} {:?} {:?}\n",
                    n.path, n.key, n.role, n.rect, n.label, n.text
                );
            }
            fs::write(format!("target/trees/{name}.txt"), tree).unwrap();
            let a11y = rt.a11y_json();
            fs::write(format!("target/trees/{name}.json"), &a11y).unwrap();
            if rt.state.blocked() {
                assert!(a11y.contains("/overlay/dialog") && !a11y.contains("menu0"));
            } else {
                assert!(a11y.contains("menu0") && a11y.contains("inspector"));
            }
            if name.ends_with("-zh") {
                assert!(a11y.contains("最大帧率") && a11y.contains("设置"));
            }
            for k in ["canvas", "inspector", "tool0", "menu0", "settings"] {
                assert!(rt.presented(k).is_some(), "missing {k}");
            }
            let ([x, y, w, h], _) = rt.presented("canvas").unwrap();
            assert!(x > 100. && y > 45. && w > 750. && h > 550.);
            let color = |x: usize, y: usize| {
                let i = (y * off.width as usize + x) * 4;
                &pixels[i..i + 3]
            };
            if !rt.state.blocked() {
                let ([sx, sy, sw, sh], _) = rt.presented("tool0/symbol").unwrap();
                let mut colors = std::collections::BTreeSet::new();
                for j in sy as usize..(sy + sh) as usize {
                    for i in sx as usize..(sx + sw) as usize {
                        colors.insert(color(i, j));
                    }
                }
                assert!(colors.len() > 4, "blank toolbar symbol");
            }
            let bg = color(x as usize + 2, y as usize + 2);
            let ink = (y as usize..(y + h) as usize)
                .step_by(3)
                .flat_map(|row| {
                    (x as usize..(x + w) as usize)
                        .step_by(3)
                        .map(move |col| (col, row))
                })
                .filter(|&(a, b)| color(a, b).iter().zip(bg).any(|(a, b)| a.abs_diff(*b) > 50))
                .count();
            assert!(ink > 70, "blank canvas {ink}");
            eprintln!(
                "saved {name} nodes={} a11y={} ink={ink} {}",
                nodes.len(),
                a11y.len(),
                bench::display(&rt.state)
            );
        }
    }
    fn image(&self) -> &slew_app::dialogs::ExportPreview {
        let Some(slew_app::dialogs::HostDialog::ExportPreview(v)) = &self.rt.state.panels.host
        else {
            panic!("missing export preview")
        };
        v
    }
    fn image_ready(&mut self) {
        self.until(|s| {
            let Some(slew_app::dialogs::HostDialog::ExportPreview(v)) = &s.panels.host else {
                panic!("lost image dialog")
            };
            assert!(v.validate().is_ok(), "{:?}", v.message());
            v.ready()
        });
    }
    fn until(&mut self, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !ready(&self.rt.state) {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "timeout {}",
                bench::display(&self.rt.state)
            );
            self.frame(None);
            std::thread::sleep(Duration::from_millis(8));
        }
        self.frame(None);
    }
    fn act(&mut self, a: slew_app::workspace::Action) {
        self.rt.update(|s, _| s.act(a, [0.; 2]));
        self.frame(None)
    }
    fn close(&mut self) {
        self.rt.update(|s, _| s.sync(Trigger::Close));
        if !self.rt.state.session.closed() {
            assert!(matches!(
                self.rt.state.panels.host,
                Some(slew_app::dialogs::HostDialog::Unsaved)
            ));
            self.frame(None);
            assert!(
                self.rt
                    .a11y_json()
                    .contains(self.rt.state.m.language().translate("Unsaved changes"))
            );
            self.click("discard")
        }
        assert!(self.rt.state.session.closed());
        assert!(self.rt.state.session.loader_stopped());
    }
    fn reveal_and_click(&mut self, key: &str) {
        self.rt
            .update(|_, tx| tx.scroll_center_unless_visible_in_instant("sidebar", key));
        self.frame(None);
        self.click(key)
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        self.click_at(x, y);
    }
    fn click_at(&mut self, x: f32, y: f32) {
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.frame(None);
    }
    fn key(&mut self, key: Key, mods: Mods) {
        let e = KeyEvent { key, mods };
        self.rt.key(e.clone());
        self.frame(None);
        self.rt.key_up(e);
        self.frame(None);
    }
    fn interactions(&mut self) {
        self.click("menu1");
        assert!(self.rt.presented("popup").is_some());
        self.key(Key::Escape, Mods::NONE);
        let (x, y) = self.rt.find("canvas").unwrap();
        self.rt.secondary_down(x, y);
        self.rt.secondary_up(x, y);
        self.frame(None);
        assert!(self.rt.presented("popup").is_some());
        self.key(Key::Escape, Mods::NONE);
        let camera = self.rt.state.view.camera;
        self.rt.button_down(x, y, PointerButton::Middle);
        self.rt.pointer_move(x + 32., y + 17.);
        self.rt.button_up(x + 32., y + 17., PointerButton::Middle);
        self.frame(None);
        assert!((self.rt.state.view.camera.offset.x - camera.offset.x - 32.).abs() < 0.2);
        let [ox, oy] = self.rt.state.slot;
        let anchor = slew_editor::Vec2F::new(x - ox, y - oy);
        let world = self.rt.state.view.camera.world_at(anchor);
        self.rt.wheel_event(rune::WheelEvent::new(0., 70.).at(x, y));
        self.frame(None);
        assert_ne!(camera.zoom, self.rt.state.view.camera.zoom);
        let delta = self.rt.state.view.camera.world_at(anchor) - world;
        assert!(delta.x.abs() < 0.1 && delta.y.abs() < 0.1);
        self.click("zoom3");
        self.click("tool0");
        assert_eq!(self.rt.state.m.editor.tool, Tool::Poke);
        let s = &self.rt.state;
        let clock =
            s.m.editor
                .session
                .circuit
                .components
                .iter()
                .find(|c| c.kind == slew_core::Kind::Clock)
                .unwrap();
        let id = clock.id;
        let old =
            s.m.editor
                .simulation
                .view
                .ports
                .get(&(id, 0))
                .unwrap()
                .text
                .clone();
        let pos = s.view.screen(clock.position);
        let (cx, cy) = (s.slot[0] + pos.x - 10., s.slot[1] + pos.y);
        self.rt.pointer_down(cx, cy);
        self.rt.pointer_up(cx, cy);
        self.frame(None);
        self.until(|s| s.m.editor.simulation.view.ports.get(&(id, 0)).unwrap().text != old);
        self.click("sim1");
        self.until(|s| s.m.editor.simulation.view.ticks > 0);
        self.click("sim2");
        self.until(|s| s.m.editor.simulation.view.ticks == 0);
        let enabled = self.rt.state.m.editor.simulation.view.enabled;
        self.click("sim0");
        self.until(|s| s.m.editor.simulation.view.enabled != enabled);
        if enabled {
            self.click("sim0");
            self.until(|s| s.m.editor.simulation.view.enabled);
        }
        bench::run(&mut self.rt.state);
        self.until(|s| s.m.editor.simulation.view.ticks > 3);
        let s = &self.rt.state;
        let [ox, oy] = s.slot;
        let mut sites = vec![];
        for c in &s.m.editor.session.circuit.components {
            let (a, b) = c.grid_bounds();
            let p = s.view.screen(c.position);
            let mid = s
                .view
                .screen(slew_core::Point::new((a.x + b.x) / 2, (a.y + b.y) / 2));
            sites.push((c.id, c.kind, p.x + ox, p.y + oy, mid.x + ox, mid.y + oy));
        }
        eprintln!("counter sites={sites:?}");
        for &(_, _, x, y, _, _) in &sites {
            self.rt.pointer_move(x, y);
            self.frame(None);
            if self.rt.state.hover.tooltip.is_some() {
                break;
            }
        }
        let tick = self.rt.state.m.editor.simulation.view.ticks;
        self.until(|s| s.m.editor.simulation.view.ticks > tick);
        for _ in 0..4 {
            self.frame(None);
            let ([x, y, w, h], _) = self
                .rt
                .presented("tip")
                .expect("stable hover while ticking");
            assert!(x >= 0. && y >= 0. && x + w <= SIZE.0 && y + h <= SIZE.1);
        }
        self.frame(Some("counter-hover"));
        self.click("tool1");
        assert_eq!(self.rt.state.m.editor.tool, Tool::Select);
        let &(id, _, _, _, x, y) = sites
            .iter()
            .find(|(_, k, ..)| *k == slew_core::Kind::Counter)
            .unwrap();
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.frame(None);
        assert_eq!(Form::target(&self.rt.state.m).unwrap().id, id);
        let old = Form::target(&self.rt.state.m).unwrap().label.clone();
        let slot = Form::build(&self.rt.state.m)
            .rows
            .into_iter()
            .find_map(|r| match r {
                Row::Field(i, name, Control::Text(..)) if name == "Label" => Some(i),
                _ => None,
            })
            .unwrap();
        self.click(&format!("prop{slot}"));
        self.key(Key::End, Mods::NONE);
        self.rt
            .ime(Ime::Preedit("中文".into(), Some((0, 3)), vec![]));
        self.frame(None);
        assert_eq!(
            self.rt
                .state
                .fields
                .model(self.rt.state.edit.unwrap())
                .unwrap()
                .preedit(),
            Some(("中文", Some((0, 3))))
        );
        assert_eq!(Form::target(&self.rt.state.m).unwrap().label, old);
        self.rt.ime(Ime::Commit("中文".into()));
        self.frame(None);
        self.key(Key::Enter, Mods::NONE);
        assert_eq!(
            Form::target(&self.rt.state.m).unwrap().label,
            format!("{old}中文")
        );
        self.frame(Some("counter-inspector"));
        self.rt.state.sync(Trigger::Close);
        assert!(!self.rt.state.session.closed());
        self.rt.state.dismiss();
        self.key(
            Key::Command('z'),
            Mods {
                cmd: true,
                ctrl: true,
                ..Mods::NONE
            },
        );
        assert_eq!(
            self.rt
                .state
                .m
                .editor
                .session
                .circuit
                .component(id)
                .unwrap()
                .label,
            old
        );
        self.rt.pointer_down(x - 60., y - 60.);
        self.rt.pointer_move(x + 50., y + 40.);
        self.frame(None);
        assert!(self.rt.state.m.editor.marquee().is_some());
        self.rt.pointer_up(x + 50., y + 40.);
        self.frame(None);
        assert!(self.rt.state.m.editor.session.selection.contains(&id));
        self.click("tool2");
        let (x, y) = self.rt.find("canvas").unwrap();
        self.rt.pointer_down(x, y);
        self.rt.pointer_move(x + 85., y + 33.);
        self.frame(None);
        let s = &self.rt.state;
        assert!(
            s.m.editor
                .preview_wire(&s.pointer.sample(s.view.camera, s.view.rect))
                .is_some()
        );
        self.rt.pointer_up(0., 0.);
        self.frame(None);
        self.key(Key::Escape, Mods::NONE);
        let e = KeyEvent {
            key: Key::Text(" ".into()),
            mods: Mods::NONE,
        };
        self.rt.key(e.clone());
        self.frame(None);
        assert!(self.rt.state.pointer.space);
        let before = self.rt.state.view.camera.offset;
        self.rt.pointer_down(x, y);
        self.rt.pointer_move(x + 28., y + 11.);
        self.rt.pointer_up(x + 28., y + 11.);
        self.frame(None);
        assert!((self.rt.state.view.camera.offset.x - before.x - 28.).abs() < 0.2);
        self.rt.key_up(e);
        self.frame(None);
        assert!(!self.rt.state.pointer.space);
        self.click("tool1");
    }
}

#[test]
fn drawable_shrinks_before_window_size_update() {
    let mut w = TestWindow::new(0);
    let stale = (w.off.width, w.off.height);
    w.off = Offscreen::new(&w.gpu.device, 960, 720);
    // The GPU error callback rejects any out-of-bounds UI or canvas scissor.
    w.frame_at_size(None, stale);
    assert_eq!(w.canvas.slots, 1);
    w.frame(None);
    assert_eq!(w.canvas.slots, 1);
    w.close()
}

#[test]
fn workbench() {
    run(false)
}

pub fn run(measure: bool) {
    for (i, name) in ["counter", "pipeline", "lumen"].into_iter().enumerate() {
        let mut w = TestWindow::new(i);
        w.frame(Some(name));
        if i == 0 {
            w.interactions();
        }
        if i != 0 {
            bench::run(&mut w.rt.state);
            w.until(|s| s.m.editor.simulation.view.ticks > 2);
        }
        if i == 2 {
            assert!(
                !w.rt
                    .state
                    .m
                    .editor
                    .simulation
                    .view
                    .plugin_rasters
                    .is_empty()
            );
        }
        for z in bench::ZOOMS {
            if !measure {
                break;
            }
            bench::zoom(&mut w.rt.state, z);
            let mut times = vec![];
            for n in 0..25 {
                w.frame(None);
                if n >= 5 {
                    times.push(w.canvas.timings);
                }
            }
            eprintln!("{name} zoom={z} {}", bench::stats(times));
        }
        if i == 2 && measure {
            bench::zoom(&mut w.rt.state, 0.52);
            w.until(|s| s.m.editor.simulation.view.ticks >= 12_000);
            w.frame(Some("lumen-login"));
            bench::demo(&mut w.rt.state);
            w.until(bench::sunset);
            w.frame(Some("lumen-art"));
        }
        w.rt.state.zoom(Zoom::Fit);
        w.click("settings");
        if i == 0 {
            w.click("category2");
            w.click("vsync");
            assert_eq!(w.rt.state.m.settings.max_frame_rate, MaxFrameRate::Vsync);
            w.click("hz120");
            assert_eq!(w.rt.state.m.settings.max_frame_rate, MaxFrameRate::Hz120);
            w.frame(Some("settings-en"));
            assert!(w.rt.a11y_json().contains("hz120") && w.rt.a11y_json().contains("vsync"));
            w.click("category0");
        }
        w.click("zh-CN");
        assert_eq!(w.rt.state.m.language(), Language::SimplifiedChinese);
        w.click("en");
        assert_eq!(w.rt.state.m.language(), Language::English);
        w.click("zh-CN");
        w.click("category2");
        w.click("dark");
        assert_eq!(w.rt.state.m.settings.theme, ThemeMode::Dark);
        w.click("hz60");
        assert_eq!(w.rt.state.m.settings.max_frame_rate, MaxFrameRate::Hz60);
        w.frame(Some(&format!("{name}-settings-zh")));
        w.click("light");
        w.click("search");
        w.key(Key::Text("Language".into()), Mods::NONE);
        assert_eq!(w.rt.state.panels.settings.query, "Language");
        assert!(w.rt.presented("zh-CN").is_some());
        w.click("dismiss");
        assert!(!w.rt.state.panels.open());
        if i > 0 {
            let active = w.rt.state.m.active_circuit();
            let other =
                w.rt.state
                    .m
                    .project()
                    .circuits
                    .iter()
                    .find(|c| c.id != active)
                    .unwrap()
                    .id;
            for id in [other, active] {
                let generation = w.canvas.generation;
                let revision = w.rt.state.session.snapshot_revision();
                w.click(&format!("circuit{id}"));
                w.click(&format!("circuit{id}"));
                w.until(|s| s.revision > revision && !s.m.editor.simulation.view.awaiting_snapshot);
                assert_eq!(w.rt.state.revision, w.rt.state.session.snapshot_revision());
                assert_eq!(w.rt.state.m.active_circuit(), id);
                assert!(w.canvas.generation > generation);
            }
        }
        w.rt.state.sync(Trigger::Close);
        assert!(w.rt.state.session.closed());
    }
}
