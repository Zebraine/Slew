#![forbid(unsafe_code)]
mod audio;
#[cfg(any(test, feature = "verify"))]
mod bench;
mod canvas;
mod fields;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(test, feature = "verify"))]
mod live;
mod placement;
mod popup;
mod render;
mod shell;
mod state;
mod symbols;
mod ui;
#[cfg(test)]
mod verification;
mod window;

use canvas::{CanvasKey, LiveScene, Picture};
use rune::{
    AppSpec, CloseResponse, QuitResponse,
    compose::{Compositor, DeviceKey, Frame},
};
use slew_app::Trigger;
use slew_render::gpu_batch::{GpuBatcher, GpuFrame};
use state::State;
use std::{path::PathBuf, time::Instant};

const MAC: bool = cfg!(target_os = "macos");
#[cfg(test)]
const SIZE: (f32, f32) = (1440., 900.);
const PREVIEW_SLOT: u32 = 124;
const SLOT: u32 = 123;
#[cfg(any(test, feature = "verify"))]
const EXAMPLES: [&str; 3] = [
    "counter.lrs",
    "pipeline-interrupt/pipeline-interrupt.lrs",
    "lumenOS/lumen_soc.lrs",
];
#[cfg(any(test, feature = "verify"))]
fn example(i: usize) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/cli")
        .join(EXAMPLES[i])
        .canonicalize()
        .unwrap()
}

#[derive(Default)]
struct CanvasPass {
    #[cfg(target_os = "linux")]
    motion: linux::Motion,
    gpu: Option<(DeviceKey, rune_gpu::TextureFormat, render::Canvas)>,
    preview: Option<render::Preview>,
    slots: u8,
    scene: Option<LiveScene>,
    batcher: GpuBatcher,
    frame: GpuFrame,
    plan: Option<slew_render::gpu_batch::LivePlan>,
    #[cfg(test)]
    cpu_patches: usize,
    #[cfg(test)]
    trace: verification::CanvasTrace,
    #[cfg(test)]
    cold: bool,
    picture: Option<Picture>,
    prepared: Option<(CanvasKey, slew_render::gpu_batch::RenderTarget)>,
    #[cfg(test)]
    work: [usize; 3],
    generation: u64,
    timings: [f64; 2],
}
impl Compositor<State> for CanvasPass {
    fn partial_frames(&self) -> bool {
        true
    }

    fn render(&mut self, f: &mut Frame<'_, State>) {
        let prepared = PreparedFrame::new(f);
        let outcome = self.draw_prepared(f, &prepared, f.target);
        self.complete(f, outcome);
    }

    fn release_gpu(&mut self) {
        self.preview = None;
        self.prepared = None;
        self.plan = None;
        self.gpu = None;
        self.picture = None;
    }
}

struct PreparedFrame {
    clear: [f32; 4],
    key: DeviceKey,
    main: Option<([f32; 4], f32)>,
    dual: bool,
    start: Instant,
    #[cfg(any(target_os = "linux", test, feature = "verify"))]
    rendering: Instant,
}

impl PreparedFrame {
    fn new(f: &mut Frame<'_, State>) -> Self {
        #[cfg(any(target_os = "linux", test, feature = "verify"))]
        let rendering = Instant::now();
        let clear = f.rt.clear_color();
        let key = f.device_key();
        let size = f.rt.viewport();
        // X11 can resize the drawable before Rune receives ConfigureNotify.
        // Bound both UI and embedded canvas scissors to the acquired surface.
        let extent = f.target.texture().size();
        f.size.0 = f.size.0.min(extent.width);
        f.size.1 = f.size.1.min(extent.height);
        // The custom effect pass prepares geometry and glyphs separately
        // from the image atlas used by workbench symbols.
        f.ui.upload_images(f.device, f.queue, &mut f.rt.images);
        f.prepare_ui();
        let start = Instant::now();
        let main = f.effect_slot(SLOT).map(|slot| (slot.rect, slot.scale));
        let dual = f.effect_slot(PREVIEW_SLOT).is_some();
        let s = &mut f.rt.state;
        s.window = size;
        if let Some(([x, y, w, h], scale)) = main
            && w >= 1.
            && h >= 1.
            && scale > 0.
        {
            s.slot = [x / scale, y / scale];
            s.device_scale = scale;
            s.canvas_pixels = [(x + w).round() - x.round(), (y + h).round() - y.round()]
                .map(|n| n.max(1.) as u32);
            s.size(w / scale, h / scale);
        }
        Self {
            clear,
            key,
            main,
            dual,
            start,
            #[cfg(any(target_os = "linux", test, feature = "verify"))]
            rendering,
        }
    }
}

struct DrawOutcome {
    preview_resized: bool,
    #[cfg(any(test, feature = "verify"))]
    rendering: Instant,
    #[cfg(any(test, feature = "verify"))]
    recorded: std::time::Duration,
}

impl CanvasPass {
    fn draw_prepared(
        &mut self,
        f: &mut Frame<'_, State>,
        prepared: &PreparedFrame,
        target: &rune_gpu::TextureView,
    ) -> DrawOutcome {
        let PreparedFrame {
            key, main, dual, ..
        } = *prepared;
        let s = &f.rt.state;
        self.slots = 0;
        if !dual {
            self.preview = None;
        }
        // A proof has an independent texture. Both the dual frame and
        // the first frame after closing it must refresh the entire window.
        let track_damage = !dual && !f.ui.retained_damage_policy().is_disabled();
        let mut current = None;
        let mut tick = false;
        // Partial damage retains its own picture and may draw with multiple clips.
        let mut next = None;
        #[cfg(test)]
        if self.cold {
            self.prepared = None;
        }
        let previous = self.prepared.take();
        if let Some((slot @ [_, _, w, h], scale)) = main
            && w >= 1.
            && h >= 1.
            && scale > 0.
        {
            let scene = self
                .scene
                .get_or_insert_with(|| LiveScene::new(scale, s.fonts.clone()));
            if self.generation != s.generation {
                self.preview = None;
                scene.clear_project_caches();
                self.batcher.clear_caches();
            }
            if !dual && !track_damage {
                next = Some(CanvasKey::new(s, scale, slot));
            }
            let compatible = previous.filter(|_| {
                self.gpu
                    .as_ref()
                    .is_some_and(|(device, format, _)| *device == key && *format == f.format)
            });
            let reuse = compatible.is_some_and(|(old, _)| Some(old) == next);
            #[cfg(test)]
            {
                self.trace = verification::CanvasTrace::start(
                    previous.map(|(old, _)| old),
                    next,
                    compatible.is_some(),
                    self.cold,
                );
            }
            if !reuse {
                #[cfg(test)]
                {
                    self.work[0] += 1;
                }
                tick = compatible
                    .zip(next)
                    .is_some_and(|((old, _), key)| old.stationary(key))
                    && self
                        .plan
                        .as_mut()
                        .is_some_and(|plan| scene.refresh(plan, s));
                #[cfg(test)]
                self.trace.refresh(self.plan.is_some(), tick);
                if !tick {
                    let retain = next.is_some();
                    #[cfg(test)]
                    let retain = retain && !self.cold;
                    let (picture, plan) = scene.record(s, scale, slot, retain);
                    current = Some(picture);
                    self.plan = plan;
                }
            }
            if track_damage && self.picture == current {
                f.effects_unchanged();
            }
        }
        #[cfg(target_os = "linux")]
        self.motion
            .presented(&f.rt.state, main.map(|(slot, _)| slot), prepared.rendering);
        let recorded = prepared.start.elapsed();
        let s = &mut f.rt.state;
        self.timings = [0., recorded.as_secs_f64() * 1e3];
        let mut preview_resized = false;
        f.ui.draw_with(f.encoder, target, prepared.clear, &mut |pass, site| {
            let preview = site.mark == PREVIEW_SLOT;
            if site.mark != SLOT && !preview {
                return;
            }
            let [x, y, w, h] = site.instance.rect;
            let scale = site.scale;
            if w < 1. || h < 1. || scale <= 0. {
                return;
            }
            let origin = [x - site.origin[0], y - site.origin[1]];
            let recreate = self
                .gpu
                .as_ref()
                .is_none_or(|(k, fmt, _)| *k != key || *fmt != site.format);
            if recreate {
                eprintln!(
                    "canvas target {:?} scale={scale} slot={:?} size={:?}",
                    site.format, site.instance.rect, site.size
                );
                eprintln!("adapter {:?}", f.device.adapter_info());
                self.preview = None;
                self.gpu = Some((key, site.format, render::Canvas::new(f.device, site.format)));
            }
            let Some((_, _, canvas)) = &mut self.gpu else {
                return;
            };
            // The project can already be loaded when the first drawable
            // arrives. Advance the GPU cache only once the canvas exists.
            if self.generation != s.generation {
                canvas.clear_textures();
                self.generation = s.generation;
            }
            if preview {
                let Some(slew_app::dialogs::HostDialog::ExportPreview(v)) = &mut s.panels.host
                else {
                    return;
                };
                self.slots |= 2;
                preview_resized |=
                    v.resize_slot(slew_editor::Vec2F::new(w / scale, h / scale), scale);
                if let (Some(display), Some(rect)) = (v.display(), v.display_bounds()) {
                    let proof = self
                        .preview
                        .get_or_insert_with(|| render::Preview::new(f.device, site.format, canvas));
                    let target = slew_render::gpu_batch::RenderTarget::embedded(
                        origin,
                        site.size,
                        [0; 4],
                        Some(site.scissor),
                    );
                    if !proof.prepare(f.device, f.queue, target, display, rect, scale) {
                        v.display_failed();
                        preview_resized = true;
                        return;
                    }
                    proof.render(pass, site.scissor);
                }
                return;
            }
            let Some(live) = &mut self.scene else {
                return;
            };
            let scene = &live.scene;
            let replay = Instant::now();
            scene.set_scale(scale);
            if tick || current.is_some() {
                #[cfg(test)]
                {
                    self.work[1] += 1;
                }
                let view = &s.m.editor.simulation.view;
                if tick {
                    tick = self
                        .plan
                        .as_mut()
                        .unwrap()
                        .patch(&mut self.batcher, scene, view, &mut self.frame)
                        .expect("canvas patch");
                    if !tick {
                        // A changed clip, instance layout or dashed path needs
                        // a complete replay before any GPU writes.
                        let (picture, plan) = live.record(s, scale, site.instance.rect, true);
                        self.plan = plan;
                        current = Some(picture);
                    }
                    #[cfg(test)]
                    {
                        self.trace.patch(tick);
                        self.cpu_patches += usize::from(tick);
                    }
                }
                if let Some(picture) = &current {
                    if let Some(plan) = &mut self.plan {
                        plan.record(
                            &mut self.batcher,
                            &live.scene,
                            view,
                            &picture.ops,
                            &picture.stamps,
                            &mut self.frame,
                        )
                    } else {
                        self.batcher.record_live_into(
                            &live.scene,
                            s.view.rect,
                            &picture.ops,
                            &picture.stamps,
                            picture.compact,
                            &mut self.frame,
                        )
                    }
                    .expect("canvas batch");
                }
            } else if next.is_none() {
                return;
            }
            let upload = Instant::now();
            let [left, top] = origin.map(|n| n.round() as u32);
            let slot = [
                left,
                top,
                ((origin[0] + w).round() as u32).saturating_sub(left),
                ((origin[1] + h).round() as u32).saturating_sub(top),
            ];
            let target = slew_render::gpu_batch::RenderTarget::embedded(
                origin,
                site.size,
                slot,
                Some(site.scissor),
            );
            // A resized attachment or changed scissor needs a fresh replay
            // plan even if the existing CPU batch still describes the scene.
            let same_target = previous.is_some_and(|(_, old)| old == target) && !recreate;
            #[cfg(test)]
            {
                self.trace.target = Some(target);
            }
            let replay_only = !tick
                && next.is_some()
                && current.is_none()
                && same_target
                && canvas.bindings_current();
            if !replay_only {
                #[cfg(test)]
                {
                    self.work[2] += 1;
                }
                if tick && same_target {
                    canvas.prepare_tick(
                        f.device,
                        f.queue,
                        &self.frame,
                        target,
                        self.plan.as_ref().unwrap().changed_textures(),
                    );
                } else {
                    canvas.prepare(f.device, f.queue, &self.frame, target);
                }
            }
            self.prepared = next.map(|key| (key, target));
            let measure = s.performance.is_some();
            #[cfg(any(test, feature = "verify"))]
            let measure = measure || s.live.is_some();
            let prepared = measure.then(|| {
                if replay_only {
                    std::time::Duration::ZERO
                } else {
                    upload.elapsed()
                }
            });
            canvas.render(pass, site.scissor);
            self.slots |= 1;
            #[cfg(test)]
            if self.cold {
                return;
            }
            self.timings = [
                upload.elapsed().as_secs_f64() * 1e3,
                (recorded + replay.elapsed()).as_secs_f64() * 1e3,
            ];
            if let (Some(overlay), Some(prepared)) = (s.performance.as_mut(), prepared) {
                let prepare = prepared.as_secs_f64() * 1e3;
                overlay.record(canvas, [prepare, self.timings[0] - prepare]);
            }
            #[cfg(any(test, feature = "verify"))]
            if let (Some(l), Some(prepared)) = (s.live.as_mut(), prepared) {
                l.batch = if !tick && current.is_none() {
                    std::time::Duration::ZERO
                } else {
                    upload - replay
                };
                l.prepare = prepared;
                l.cache = canvas.cache_stats();
            }
            #[cfg(any(test, feature = "verify"))]
            if let Some(probe) = s.probe.as_mut() {
                probe.record(
                    s.view.camera.zoom,
                    self.timings,
                    canvas.last_frame_stats(),
                    canvas.cache_stats(),
                );
            }
        });
        let previous = self.picture.take();
        if track_damage {
            self.picture = current.take();
        }
        if let (Some(scene), Some(spare)) = (&mut self.scene, current.or(previous)) {
            scene.recycle(spare);
        }
        DrawOutcome {
            preview_resized,
            #[cfg(any(test, feature = "verify"))]
            rendering: prepared.rendering,
            #[cfg(any(test, feature = "verify"))]
            recorded,
        }
    }

    fn complete(&self, f: &mut Frame<'_, State>, outcome: DrawOutcome) {
        let s = &mut f.rt.state;
        s.frames += 1;
        if !s.session.closed() {
            s.session.frame_opportunity()();
        }
        #[cfg(any(test, feature = "verify"))]
        if s.live.is_some()
            && matches!(s.panels.host, Some(slew_app::dialogs::HostDialog::Unsaved))
            && f.rt.presented("discard").is_some()
            && f.rt.a11y_json().contains("Unsaved changes")
        {
            f.rt.state.live.as_mut().unwrap().veto_frame = true;
        }
        #[cfg(any(test, feature = "verify"))]
        if let Some(mut live) = f.rt.state.live.take() {
            if live.metrics()
                && let Some((_, _, canvas)) = &self.gpu
            {
                if f.rt.state.frames == 1 {
                    eprintln!("retained damage policy {:?}", f.ui.retained_damage_policy());
                }
                let cache = live.cache;
                eprintln!(
                    "frame n={} zoom={} ticks={} revision={} slots={} encode_ms={:.4} canvas_ms={:.4} ui_ms={:.4} time={:.6} scene_ms={:.4} batch_ms={:.4} prepare_ms={:.4} refresh_ms={:.5} hover_ms={:.5} draws={} instances={} pages={} entries={} bytes={} resets={} dedicated={} active={} visible={} pointer={} symbols={}",
                    f.rt.state.frames,
                    f.rt.state.view.camera.zoom,
                    f.rt.state.m.editor.simulation.view.ticks,
                    f.rt.state.revision,
                    self.slots,
                    self.timings[0],
                    self.timings[1],
                    f.update_ms + outcome.rendering.elapsed().as_secs_f64() * 1e3,
                    live.elapsed().as_secs_f64(),
                    outcome.recorded.as_secs_f64() * 1e3,
                    live.batch.as_secs_f64() * 1e3,
                    live.prepare.as_secs_f64() * 1e3,
                    std::mem::take(&mut live.refresh).as_secs_f64() * 1e3,
                    std::mem::take(&mut live.hover).as_secs_f64() * 1e3,
                    canvas.last_frame_stats().draws,
                    canvas.instances(),
                    cache.atlas_pages,
                    cache.atlas_entries,
                    cache.atlas_bytes,
                    cache.atlas_resets,
                    cache.dedicated_textures,
                    f.rt.state.active,
                    f.rt.state.visible,
                    f.rt.state.pointer.at.is_some(),
                    f.rt.state.symbols.borrow().usage().0,
                );
            }
            live.after_frame(f.rt);
            f.rt.state.live = Some(live);
        }
        // Only the preview sample and fit percentage depend on slot layout.
        // Refresh them once after first layout and after any resize.
        if outcome.preview_resized {
            f.rt.invalidate();
        }
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    // Keep the Windows console subsystem so packaging can capture this probe.
    if first.as_deref() == Some(std::ffi::OsStr::new("--print-plugin-runtime")) {
        println!(
            r#"{{"abi":{},"private_disk_cache":{}}}"#,
            slew_core::plugin::api::ABI_VERSION,
            cfg!(target_os = "linux")
        );
        return;
    }
    #[cfg(any(test, feature = "verify"))]
    let (mode, path) = if first.as_deref() == Some(std::ffi::OsStr::new("--verify")) {
        let mode = args.next().expect("missing verification mode");
        (
            Some(mode.into_string().expect("invalid verification mode")),
            Some(args.next().map_or_else(|| example(0), PathBuf::from)),
        )
    } else {
        (None, first.map(PathBuf::from))
    };
    #[cfg(not(any(test, feature = "verify")))]
    let (mode, path) = {
        if first.as_deref() == Some(std::ffi::OsStr::new("--verify")) {
            eprintln!("slew: --verify requires a build with --features verify");
            std::process::exit(2);
        }
        (None, first.map(PathBuf::from))
    };
    rune::set_app_id("slew");
    let mut model = slew_app::WorkspaceState::default();
    let prefs = slew_app::Preferences::load(&mut model);
    let saved = prefs.initial_window(&model);
    let canvas = CanvasPass::default();
    #[cfg(target_os = "linux")]
    let motion = canvas.motion.clone();
    let build = move |displays: &[rune::Display], positioned| {
        let host = window::Host::new(saved, displays, positioned);
        let mut spec = AppSpec::without_init("Slew", host.size(), ui::view);
        spec.min_size = Some(host.minimum());
        spec.setup = Some(|s, wake| {
            let _ = s.wake.set(wake);
        });
        spec.poll = Some(State::poll);
        spec.on_key = Some(|s, e, tx| s.key(e, true, tx));
        let created = host.handle.clone();
        let released = created.clone();
        let initial = host.current;
        let app = spec
            .with_init(move || State::start(path, mode, model, prefs, host))
            .on_window(move |handle| *created.borrow_mut() = Some(handle.clone()))
            .on_window_released(move |_| *released.borrow_mut() = None)
            .on_key_capture(State::capture)
            .on_key_up_capture(|s, e, tx| s.key(e, false, tx))
            .on_modifiers(|s, m, _| {
                s.pointer.mods = slew_app::input::modifiers(state::mods(m), MAC)
            })
            .on_ime(|s, e, _| s.composition(e))
            .on_focus(|s, active, _| {
                s.active = active;
                if !active {
                    s.placement = None;
                    s.popup = None;
                    s.m.blur();
                    s.pointer = Default::default();
                    s.update_hover();
                    s.sync(Trigger::Workspace);
                }
                s.present()
            })
            .on_visibility(|s, v, _| {
                s.visible = v;
                s.present()
            })
            .on_close_request(|s, _| {
                eprintln!("native close request");
                s.sync(Trigger::Close);
                if s.session.closed() {
                    CloseResponse::Close
                } else {
                    CloseResponse::Defer
                }
            })
            .on_quit_request(|s, _| {
                s.sync(Trigger::Close);
                if s.session.closed() {
                    QuitResponse::Quit
                } else {
                    QuitResponse::Defer
                }
            })
            .compositor(canvas)
            .maximized(initial.maximized);
        match initial.x.zip(initial.y) {
            Some((x, y)) => app.logical_position((x.into(), y.into())),
            None => app,
        }
    };
    #[cfg(target_os = "linux")]
    if let Err(error) = linux::run(build, motion) {
        eprintln!("slew: {error}");
        std::process::exit(1);
    }
    #[cfg(not(target_os = "linux"))]
    rune::run_windows(move |displays| [window::spec(build(displays, true))]);
}
