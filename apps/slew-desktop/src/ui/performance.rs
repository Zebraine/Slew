//! Session-local diagnostics. Sampling runs on ordinary workbench polls.
//! Rendering reads the previous completed canvas pass without a GPU readback.
#![forbid(unsafe_code)]
use super::*;
use crate::render::{Canvas, TextureCacheStats};
use slew_editor::{
    shortcuts::{Chord, Scope},
    simulation::frequency,
};
use std::time::{Duration, Instant};

pub struct Performance {
    since: Instant,
    frames: u64,
    fps: Option<f64>,
    first_frame: bool,
    timings: [f64; 2],
    draws: usize,
    instances: usize,
    textures: TextureCacheStats,
}

impl Performance {
    fn new(frames: u64) -> Self {
        Self {
            since: Instant::now(),
            frames,
            fps: None,
            first_frame: true,
            timings: [0.; 2],
            draws: 0,
            instances: 0,
            textures: Default::default(),
        }
    }

    pub fn record(&mut self, canvas: &Canvas, timings: [f64; 2]) {
        self.timings = timings;
        self.draws = canvas.last_frame_stats().draws;
        self.instances = canvas.instances();
        self.textures = canvas.cache_stats();
    }

    pub fn sample(&mut self, frames: u64, now: Instant) -> bool {
        // Populate a newly opened card even when the simulator is paused.
        if self.first_frame && frames > self.frames {
            self.first_frame = false;
            self.frames = frames;
            return true;
        }
        let elapsed = now.duration_since(self.since);
        if elapsed < Duration::from_millis(500) {
            return false;
        }
        // A lone frame can be the final idle readout. Do not animate the
        // counter itself or create a perpetual redraw loop at rest.
        let count = frames - self.frames;
        let idle = count <= 1;
        let refresh = idle && self.fps != Some(0.);
        self.fps = Some(if idle {
            0.
        } else {
            count as f64 / elapsed.as_secs_f64()
        });
        self.frames = frames;
        self.since = now;
        refresh
    }

    pub(super) fn card(&self, s: &State, t: Theme, right: f32, available: f32, height: f32) -> El {
        let scale = t
            .font_scale
            .min(available / 320.)
            .min(height / 210.)
            .max(0.);
        let width = 296. * scale;
        let f = |mut font: tok::TextStyle| {
            font.size *= scale;
            font.line_height *= scale;
            font
        };
        let line = |key: &str, name: &str, value: String| {
            row()
                .key(key)
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text(tr(name))
                        .key("label")
                        .font(f(type_::LABEL))
                        .color(t.text_secondary),
                )
                .child(text(value).key("value").font(f(type_::LABEL)).color(t.text))
        };
        let frame = if let Some(fps) = self.fps.filter(|&fps| fps > 0.) {
            format!("{fps:.1} FPS   ·   {:.2} ms", 1000. / fps)
        } else {
            "0 FPS   ·   — ms".to_owned()
        };
        let [prepare, encode] = self.timings;
        let cache = self.textures;
        let (entries, bytes) = s.symbols.borrow().usage();
        let view = &s.m.editor.simulation.view;
        let actual = if view.clock_running() {
            view.actual_tick_hz
        } else {
            0.
        };
        let circuit = &s.m.editor.session.circuit;
        let count = |n: usize, one: &str, many: &str| {
            format!("{n} {}", tr(if n == 1 { one } else { many }))
        };
        col()
            .key("performance")
            .inert()
            .wheel_passes_below()
            .absolute(right - width - 12. * scale, 12. * scale)
            .w(width)
            .padding(12. * scale)
            .gap(4. * scale)
            .radius(9.)
            .fill(t.card.alpha(0.96))
            .border(1., t.card_border)
            .shadow(4., 14., t.shadow)
            .child(
                row()
                    .key("frame")
                    .w_full()
                    .center_y()
                    .justify_between()
                    .child(
                        text(tr("UI"))
                            .key("label")
                            .font(f(type_::SECTION))
                            .color(t.text_secondary),
                    )
                    .child(text(frame).key("value").font(f(type_::TITLE)).color(t.text)),
            )
            .child(el().key("divider").w_full().h(1.).fill(t.separator))
            .child(line(
                "canvasTime",
                "Prepare + encode",
                format!("{prepare:.3} + {encode:.3} ms"),
            ))
            .child(line(
                "gpu",
                "GPU",
                format!(
                    "{}   ·   {}",
                    count(self.draws, "draw", "draws"),
                    count(self.instances, "instance", "instances")
                ),
            ))
            .child(line(
                "atlas",
                "Atlas",
                format!(
                    "{}   ·   {}   ·   {:.1} MiB",
                    count(cache.atlas_pages, "page", "pages"),
                    count(cache.atlas_entries, "entry", "entries"),
                    cache.atlas_bytes as f64 / 1048576.
                ),
            ))
            .child(line(
                "dedicated",
                "Dedicated textures",
                cache.dedicated_textures.to_string(),
            ))
            .child(line(
                "symbols",
                "Symbols",
                format!(
                    "{}   ·   {:.2} MiB",
                    count(entries, "entry", "entries"),
                    bytes as f64 / 1048576.
                ),
            ))
            .child(el().key("rule").w_full().h(1.).fill(t.separator))
            .child(line(
                "clock",
                "Ticks",
                format!(
                    "{}   ·   {}",
                    frequency::target_label(s.m.settings.tick_hz),
                    slew_editor::tf!("Actual: {} Hz", frequency::format_actual(actual))
                ),
            ))
            .child(line(
                "circuit",
                "Circuit",
                format!(
                    "{}   ·   {}",
                    count(circuit.components.len(), "Component", "Components"),
                    count(circuit.wires.len(), "Wire", "Wires")
                ),
            ))
    }
}

impl State {
    pub fn toggle_performance(&mut self) {
        self.performance = self
            .performance
            .is_none()
            .then(|| Performance::new(self.frames));
    }

    pub fn performance_key_available(&self) -> bool {
        let scope = if self.art() {
            Scope::Appearance
        } else {
            Scope::Canvas
        };
        self.m
            .settings
            .shortcuts
            .command(
                Chord::from_key("F12", false, false, false, false),
                scope,
                MAC,
            )
            .is_none()
    }
}
