//! Optional instrumented live run. No readback or extra GPU submission.
use crate::{
    State, example,
    render::{FrameStats, TextureCacheStats},
};
use slew_app::{
    Trigger,
    dialogs::Response,
    workspace::{Action, WorkspaceExt, Zoom},
};
use slew_editor::{FileAction, SimulationAction as Sim};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    time::{Duration, Instant},
};

pub const ZOOMS: [f32; 4] = [0.25, 0.5, 1., 2.];
#[cfg(not(target_os = "linux"))]
pub fn rss() -> String {
    "RSS unavailable".into()
}
#[cfg(target_os = "linux")]
pub fn rss() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .unwrap_or("")
        .to_owned()
}
pub fn stats(mut samples: Vec<[f64; 2]>) -> String {
    let mut msg = String::new();
    for (i, name) in ["encode", "total"].into_iter().enumerate() {
        samples.sort_by(|a, b| a[i].total_cmp(&b[i]));
        let median = samples[(samples.len() - 1) / 2][i];
        let p95 = samples[(samples.len() * 95).div_ceil(100) - 1][i];
        msg += &format!("{name}={median:.3}/{p95:.3}ms ");
    }
    msg
}
pub fn display(s: &State) -> String {
    let v = &s.m.editor.simulation.view;
    let mut out = format!(
        "ticks={} steps={} errors={} issues={}",
        v.ticks,
        v.steps,
        v.plugin_error_count,
        v.issues.len()
    );
    for c in &s.m.editor.session.circuit.components {
        if let Some(plugin) = &c.plugin {
            let mut hash = DefaultHasher::new();
            if let Some(img) = v.plugin_rasters.get(&c.id) {
                img.pixels.hash(&mut hash);
                out += &format!(" rev={}", img.revision);
            }
            if let Some(g) = v.plugin_graphics.get(&c.id) {
                format!("{g:?}").hash(&mut hash);
            }
            out += &format!(" {}={:x}", plugin.tool.name, hash.finish());
        }
    }
    out
}
pub fn zoom(s: &mut State, z: f32) {
    s.zoom(Zoom::Fit);
    s.view.camera.zoom_at(z, slew_editor::Vec2F::splat(62.));
}

pub fn demo(s: &mut State) {
    s.m.editor.set_tool(slew_editor::editor::Tool::Poke);
    let Some(id) =
        s.m.editor
            .session
            .circuit
            .components
            .iter()
            .find(|c| {
                c.plugin
                    .as_ref()
                    .is_some_and(|p| p.tool.id == "ext_keyboard")
            })
            .map(|c| c.id)
    else {
        return;
    };
    let m = &mut *s.m;
    assert!(m.editor.focus_plugin_keyboard(id, &m.libraries));
    for command in ["lumen", "py /demo/art.py"] {
        assert!(s.m.text(command));
        for pressed in [true, false] {
            let e = slew_app::input::key_event("enter", Default::default(), false, pressed, false)
                .unwrap();
            s.m.key(e, false);
        }
    }
    s.sync(Trigger::Workspace);
    eprintln!("typed login and art command {}", display(s));
}
pub fn sunset(s: &State) -> bool {
    s.m.editor
        .simulation
        .view
        .plugin_rasters
        .values()
        .any(|img| {
            let test = |x: usize, y: usize, color: [u8; 4]| {
                let i = 4 * (y * 160 + x);
                img.pixels[i..i + 4] == color
            };
            img.width == 160
                && img.height == 120
                && test(0, 0, [0, 36, 255, 255])
                && test(80, 76, [255, 255, 0, 255])
                && test(80, 83, [255, 145, 0, 255])
                && test(0, 119, [0, 0, 85, 255])
        })
}
pub fn run(s: &mut State) {
    let m = &mut *s.m;
    let sim = &mut m.editor.simulation;
    if !sim.view.enabled {
        sim.actions.push(Sim::ToggleEnabled)
    }
    if !sim.view.automatic_ticks && sim.view.has_clocks {
        sim.actions.push(Sim::ToggleTicks)
    }
    sim.set_tick_rate(
        &mut m.settings.tick_hz,
        slew_editor::TickHz::new(32768).unwrap(),
    );
    if !sim.view.has_clocks {
        sim.actions.push(Sim::Tick);
    }
    s.sync(Trigger::Workspace);
}
pub struct Probe {
    start: Instant,
    ready: Option<Instant>,
    zoom: usize,
    samples: Vec<[f64; 2]>,
    switches: usize,
    circuit_switches: usize,
    circuits: Option<[slew_core::Id; 2]>,
    original: Option<PathBuf>,
    wait: u64,
    typed: bool,
    finished: bool,
}
impl Probe {
    pub fn new() -> Self {
        eprintln!("launch {}", rss());
        Self {
            start: Instant::now(),
            ready: None,
            zoom: 0,
            samples: vec![],
            switches: 0,
            circuit_switches: 0,
            circuits: None,
            original: None,
            wait: 0,
            typed: false,
            finished: false,
        }
    }
    pub fn record(&mut self, z: f32, t: [f64; 2], frame: FrameStats, cache: TextureCacheStats) {
        if self.ready.is_some() && ZOOMS.get(self.zoom) == Some(&z) {
            self.samples.push(t);
            if self.samples.len() == 25 {
                eprintln!(
                    "zoom={z} {}draws={} quads={} texture_draws={} pages={} dedicated={}",
                    stats(self.samples[5..].to_vec()),
                    frame.draws,
                    frame.texture_quads,
                    frame.texture_draws,
                    cache.atlas_pages,
                    cache.dedicated_textures
                );
                self.zoom += 1;
                self.samples.clear();
            }
        }
    }
    pub fn step(&mut self, s: &mut State, tx: &mut rune::Tx) -> bool {
        if self.finished {
            return false;
        }
        if self.start.elapsed() > Duration::from_secs(90) {
            eprintln!("probe timeout {}", display(s));
            self.finished = true;
            tx.request_quit();
            return true;
        }
        if s.session.loading()
            || s.m.editor.simulation.view.awaiting_snapshot
            || s.frames <= self.wait
            || s.doc.path.is_none()
        {
            return true;
        }
        if self.switches > 0 && self.wait > 0 {
            self.wait = 0;
            return true;
        }
        let Some(ready) = self.ready else {
            self.ready = Some(Instant::now());
            self.original = s.doc.path.clone();
            eprintln!(
                "ready {:?} {:?} {} {} circuits={}",
                self.original,
                self.start.elapsed(),
                rss(),
                display(s),
                s.m.project().circuits.len()
            );
            run(s);
            return true;
        };
        if let Some(&z) = ZOOMS.get(self.zoom) {
            if s.view.camera.zoom != z || s.fit {
                zoom(s, z);
            }
            return true;
        }
        let path = self.original.as_ref().unwrap();
        let ticks = s.m.editor.simulation.view.ticks;
        if self.switches == 0 {
            if path.ends_with("lumen_soc.lrs") {
                if ticks >= 12000 && !self.typed {
                    demo(s);
                    self.typed = true;
                }
                if !sunset(s) && ready.elapsed().as_secs() < 82 {
                    return true;
                }
                eprintln!("sunset={}", sunset(s));
            }
            if ready.elapsed().as_secs_f32() < 2. {
                return true;
            }
        }
        if self.circuits.is_none() {
            eprintln!(
                "switch={} time={:?} path={:?} {} {}",
                self.switches,
                ready.elapsed(),
                s.doc.path,
                rss(),
                display(s)
            );
        }
        if self.switches == 6 {
            let active = s.m.active_circuit();
            if self.circuits.is_none()
                && let Some(other) = s.m.project().circuits.iter().find(|c| c.id != active)
            {
                self.circuits = Some([active, other.id]);
            }
            if let Some(ids) = self.circuits {
                assert_eq!(ids[self.circuit_switches % 2], active);
                eprintln!(
                    "circuit={} id={active} generation={} {} name={}",
                    self.circuit_switches,
                    s.generation,
                    rss(),
                    s.m.circuit_name()
                );
                if self.circuit_switches < 6 {
                    self.circuit_switches += 1;
                    self.wait = s.frames + 2;
                    s.act(Action::Open(ids[self.circuit_switches % 2], false), [0.; 2]);
                    return true;
                }
            }
            eprintln!("probe complete");
            self.finished = true;
            if std::env::var_os("SLEW_WAIT_CLOSE").is_none() {
                tx.request_quit();
            }
            return true;
        }
        let target = if self.switches.is_multiple_of(2) {
            example(usize::from(path.ends_with("counter.lrs")))
        } else {
            path.clone()
        };
        self.switches += 1;
        self.wait = s.frames + 2;
        s.act(Action::File(FileAction::Open), [0.; 2]);
        s.answer(Response::Pick(target));
        true
    }
}
