#![forbid(unsafe_code)]
//! Opt-in native verification, enabled only by the internal --verify switch.
mod interaction;
use crate::{State, bench, example, render::TextureCacheStats};
use slew_app::{
    dialogs::{Event, HostDialog, Response},
    workspace::{Action, WorkspaceExt},
};
use slew_editor::{FileAction, MaxFrameRate, editor::Tool};
use std::time::{Duration, Instant};
#[derive(Default)]
pub struct Live {
    pub cache: TextureCacheStats,
    pub refresh: Duration,
    pub hover: Duration,
    pub batch: Duration,
    pub prepare: Duration,
    pub veto_frame: bool,
    mode: String,
    step: usize,
    clipboard_ok: bool,
    settled: Option<(Instant, u64)>,
    revision: u64,
    generation: u64,
    circuit: Option<[slew_core::Id; 2]>,
    ticks: u64,
}
impl Live {
    pub fn new(mode: String) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }
    fn ready(&mut self, s: &State) -> bool {
        if s.doc.path.is_none()
            || s.session.loading()
            || s.revision <= self.revision
            || s.m.editor.simulation.view.awaiting_snapshot
            || s.generation <= self.generation
            || s.fit
        {
            return false;
        }
        let (time, frame) = self.settled.get_or_insert((Instant::now(), s.frames));
        s.frames >= *frame + 6 && time.elapsed() >= Duration::from_millis(125)
    }
    fn sample(&self, s: &State, kind: &str, n: usize) {
        let rss = bench::rss();
        let kib = rss.split_whitespace().nth(1).unwrap();
        let c = self.cache;
        eprintln!(
            "sample {kind} {n} {kib} {} {} {} {} {} {} {} {} {} {} symbols={}",
            c.generation,
            c.atlas_pages,
            c.atlas_entries,
            c.dedicated_textures,
            c.atlas_bytes,
            c.dedicated_bytes,
            c.atlas_resets,
            s.revision,
            s.frames,
            s.m.circuit_name(),
            s.symbols.borrow().rasterizations
        );
    }
    fn soak(&mut self, s: &mut State, tx: &mut rune::Tx) {
        if !self.ready(s) {
            return;
        }
        assert_eq!(self.cache.generation, s.generation);
        self.revision = s.revision;
        self.generation = s.generation;
        self.settled = None;
        const ROUNDS: usize = 30;
        if self.step <= 3 * ROUNDS {
            let i = self.step % 3;
            assert_eq!(s.doc.path, Some(example(i)));
            if i == 0 {
                self.sample(s, "project", self.step / 3)
            }
            let next = if self.step == 3 * ROUNDS {
                2
            } else {
                (i + 1) % 3
            };
            s.act(Action::File(FileAction::Open), [0.; 2]);
            assert!(s.panels.picker().is_some());
            s.answer(Response::Pick(example(next)));
        } else {
            assert_eq!(s.doc.path, Some(example(2)));
            let i = self.step - (3 * ROUNDS + 1);
            let active = s.m.active_circuit();
            let ids = *self.circuit.get_or_insert_with(|| {
                let p = s.m.project();
                let other = p
                    .named("ControlUnit")
                    .filter(|c| c.id != active)
                    .or_else(|| p.circuits.iter().find(|c| c.id != active))
                    .unwrap();
                eprintln!("alternating {} <-> {}", s.m.circuit_name(), other.name);
                [active, other.id]
            });
            assert_eq!(active, ids[i % 2]);
            if i.is_multiple_of(2) {
                self.sample(s, "circuit", i / 2)
            }
            if i == 2 * ROUNDS {
                eprintln!("soak complete");
                s.sync(slew_app::Trigger::Close);
                assert!(s.session.closed());
                tx.quit();
                return;
            }
            s.act(Action::Open(ids[(i + 1) % 2], false), [0.; 2])
        }
        self.step += 1;
    }
    fn dirty(&mut self, s: &mut State, tx: &mut rune::Tx) {
        if self.step == 0 && self.ready(s) {
            assert!(!s.doc.dirty);
            let id =
                s.m.editor
                    .session
                    .circuit
                    .components
                    .iter()
                    .find(|c| c.kind == slew_core::Kind::Counter)
                    .unwrap()
                    .id;
            s.act(Action::Tool(Tool::Select), [0.; 2]);
            s.m.editor.session.selection.insert(id);
            s.act(Action::Delete, [0.; 2]);
            assert!(s.doc.dirty && s.m.editor.session.circuit.component(id).is_none());
            eprintln!(
                "dirty ready removed counter {id} dirty={} frames={}",
                s.doc.dirty, s.frames
            );
            self.step = 1;
        } else if self.step == 1 && self.veto_frame {
            assert!(!s.session.closed() && matches!(s.panels.host, Some(HostDialog::Unsaved)));
            eprintln!(
                "veto presented HostDialog::Unsaved discard=true closed=false frames={}",
                s.frames
            );
            self.step = 2;
        } else if self.step == 2
            && std::path::Path::new(&format!("target/discard-{}", std::process::id())).is_file()
        {
            eprintln!("trigger Discard");
            s.act(Action::Panel(Event::Respond(Response::Discard)), [0.; 2]);
            assert!(s.session.closed());
            tx.quit();
        }
    }
    fn pace(&mut self, s: &mut State, tx: &mut rune::Tx) {
        if self.step == 0 {
            if !self.ready(s) {
                return;
            }
            bench::run(s);
            self.step = 1;
            self.settled = None;
        }
        let (time, frame) = *self.settled.get_or_insert_with(|| {
            self.revision = s.revision;
            self.ticks = s.m.editor.simulation.view.ticks;
            s.active = self.step != 4;
            s.visible = self.step != 5;
            s.m.settings.max_frame_rate = match self.step {
                1 => MaxFrameRate::Hz60,
                2 => MaxFrameRate::Hz120,
                _ => MaxFrameRate::Vsync,
            };
            s.present();
            (Instant::now(), s.frames)
        });
        if time.elapsed() < Duration::from_millis(1500) {
            return;
        }
        eprintln!(
            "pacing phase={} active={} visible={} elapsed_ms={} frames={} revisions={} ticks={}",
            self.step,
            s.active,
            s.visible,
            time.elapsed().as_millis(),
            s.frames - frame,
            s.revision - self.revision,
            s.m.editor.simulation.view.ticks - self.ticks
        );
        if self.step == 6 {
            eprintln!("pacing complete");
            s.sync(slew_app::Trigger::Close);
            assert!(s.session.closed());
            tx.quit();
            return;
        }
        self.step += 1;
        self.settled = None;
    }
    // Observe real window events without forcing paints or overriding the
    // visibility and focus values supplied by the native host.
    fn observe(&mut self, s: &mut State, tx: &mut rune::Tx) -> bool {
        tx.wake_after_key(rune::WakeKey::new(4), Duration::from_millis(100));
        if self.step == 0 {
            if !self.ready(s) {
                return true;
            }
            bench::run(s);
            self.step = 1;
            self.settled = Some((Instant::now(), s.frames));
            eprintln!("observe started");
        }
        let (start, frame) = self.settled.unwrap();
        if start.elapsed() >= Duration::from_millis(500) {
            let v = &s.m.editor.simulation.view;
            assert_eq!(v.plugin_error_count, 0);
            assert!(v.ticks >= self.ticks);
            eprintln!(
                "observe ms={} active={} visible={} frames={} revisions={} ticks={} delta={} rasters={}",
                start.elapsed().as_millis(),
                s.active,
                s.visible,
                s.frames - frame,
                s.revision - self.revision,
                v.ticks,
                v.ticks - self.ticks,
                v.plugin_rasters.len()
            );
            self.ticks = v.ticks;
            self.revision = s.revision;
            self.settled = Some((Instant::now(), s.frames));
        }
        if self.mode == "sunset" {
            match self.step {
                1 if self.ticks >= 12_000 => {
                    eprintln!("capture greeter {}", bench::display(s));
                    bench::demo(s);
                    self.step = 2;
                }
                2 if bench::sunset(s) => {
                    eprintln!("capture sunset {}", bench::display(s));
                    self.step = 3;
                }
                _ => {}
            }
        }
        false
    }

    pub fn metrics(&self) -> bool {
        matches!(
            self.mode.as_str(),
            "metrics" | "metrics-fit" | "metrics-100"
        )
    }
    pub fn elapsed(&self) -> Duration {
        self.settled.map_or(Duration::ZERO, |(t, _)| t.elapsed())
    }
    fn measure(&mut self, s: &mut State, tx: &mut rune::Tx) -> bool {
        // As in the pacing probe, keep the foreground publisher policy
        // even if the compositor moves keyboard focus to another client.
        if !s.active {
            s.active = true;
            s.present();
        }
        if self.step == 0 {
            if !self.ready(s) {
                tx.wake_after_key(rune::WakeKey::new(4), Duration::from_millis(20));
                return true;
            }
            s.zoom(slew_app::workspace::Zoom::Fit);
            if self.mode == "metrics-100" {
                s.zoom(slew_app::workspace::Zoom::Set(1.));
            }
            s.m.settings.max_frame_rate = MaxFrameRate::Vsync;
            bench::run(s);
            self.settled = Some((Instant::now(), s.frames));
            self.step = 1;
            eprintln!(
                "metrics started viewport={:?} interval={:?}",
                s.view.rect, s.interval
            );
            return true;
        }
        if self.elapsed() >= Duration::from_secs(6) {
            s.sync(slew_app::Trigger::Close);
            assert!(s.session.closed());
            tx.quit();
        }
        false
    }
    pub fn poll(&mut self, s: &mut State, tx: &mut rune::Tx) -> bool {
        match self.mode.as_str() {
            "audit" | "smoke" | "clipboard" | "chrome" | "dialogs" => {
                tx.wake_after_key(rune::WakeKey::new(4), Duration::from_millis(85));
                return true;
            }
            "metrics" => return false,
            "metrics-fit" | "metrics-100" => return self.measure(s, tx),
            "observe" | "sunset" => return self.observe(s, tx),
            "soak" => self.soak(s, tx),
            "dirty" => self.dirty(s, tx),
            "pacing" => self.pace(s, tx),
            _ => panic!("unknown verification mode"),
        }
        let pacing = self.mode == "pacing" && self.step > 0;
        tx.wake_after_key(
            rune::WakeKey::new(4),
            Duration::from_millis(if pacing { 20 } else { 12 }),
        );
        !pacing
    }
}
