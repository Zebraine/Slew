//! Native fixtures shared by the live tests and release benchmark only.
use image::RgbaImage;
use slew_core::{Kind, Project};
use slew_editor::{
    Camera, Editor, PointF, RectF, Settings, SimulationView, ThemeMode, Vec2F,
    appearance::AppearanceEditor,
    bounds,
    drawing::{self, Viewport},
    scene::DrawOp,
    simulation::values::{input_value, probe_text, signal},
};
use slew_plugin::{Plugin, Registry};
use slew_render::{SceneSink, cpu, gpu_batch::GpuBatcher, text::RasterMode};
use slew_sim::ProjectSimulator;
use std::{fs, path::Path, sync::Arc};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq)]
pub enum Case {
    Counter,
    Pipeline,
    Lumen,
    Symbol,
}

pub const CASES: [Case; 4] = [Case::Counter, Case::Pipeline, Case::Lumen, Case::Symbol];

impl Case {
    pub fn name(self) -> &'static str {
        match self {
            Self::Counter => "counter-t6",
            Self::Pipeline => "pipeline-dark",
            Self::Lumen => "lumen-t100",
            Self::Symbol => "alu-symbol",
        }
    }

    pub fn load(self) -> Result<Fixture> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/cli")
            .join(match self {
                Self::Counter => "counter.lrs",
                Self::Pipeline | Self::Symbol => "pipeline-interrupt/pipeline-interrupt.lrs",
                Self::Lumen => "lumenOS/lumen_soc.lrs",
            });
        let project = slew_file::parse_native(&fs::read(&path)?)?;
        let settings = Settings {
            theme: if self == Self::Pipeline {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            show_grid: true,
            ..Default::default()
        };
        let (project, view, bounds) = if self == Self::Symbol {
            let alu = project.named("◆ALU").ok_or("No ◆ALU circuit")?;
            let (a, b) = alu
                .circuit
                .appearance
                .as_ref()
                .ok_or("No custom symbol")?
                .bounds();
            (
                Project::single(&alu.name, alu.circuit.clone()),
                SimulationView::default(),
                RectF::from_points(bounds::pos(a), bounds::pos(b)),
            )
        } else {
            let ticks = if self == Self::Counter { 6 } else { 100 };
            let view = simulate(&project, path.parent().unwrap(), ticks)?;
            let circuit = &project.main_circuit().circuit;
            let mut bounds = RectF::EMPTY;
            for c in &circuit.components {
                bounds = bounds.union(bounds::bounds(c));
            }
            for w in &circuit.wires {
                bounds.extend_with(bounds::pos(w.a));
                bounds.extend_with(bounds::pos(w.b));
            }
            (project, view, bounds)
        };
        let mut fixture = Fixture {
            case: self,
            project,
            settings,
            view,
            bounds,
        };
        // Include measured labels and plugin ink before adding world-space padding.
        let sink = SceneSink::new(1.);
        fixture.draw(
            &sink,
            &Viewport {
                rect: bounds,
                camera: Camera {
                    zoom: 1.,
                    offset: -bounds.min.to_vec(),
                },
            },
        );
        for op in sink.take() {
            fixture.bounds = fixture.bounds.union(op.bounds(&sink));
        }
        fixture.bounds = fixture.bounds.expand(40.);
        Ok(fixture)
    }
}

fn simulate(project: &Project, directory: &Path, ticks: u64) -> Result<SimulationView> {
    let mut plugins = Registry::default();
    for source in &project.plugin_sources {
        let definitions = project
            .circuits
            .iter()
            .flat_map(|d| &d.circuit.components)
            .filter_map(|c| c.plugin.as_ref())
            .filter(|p| p.plugin == source.plugin && p.version == source.version);
        let plugin = Plugin::load(&fs::read(directory.join(&source.path))?)?;
        plugin.check_dependency(&source.plugin, &source.version, definitions)?;
        plugins.insert(plugin)?;
    }
    let mut sim = ProjectSimulator::default();
    sim.set_headless(true);
    sim.set_plugins(plugins);
    sim.synchronize(project, project.main);
    sim.prepare()?;
    sim.settle()?;
    for _ in 0..ticks {
        if !sim.tick() {
            return Err("Clock failed to advance".into());
        }
        sim.settle()?;
    }
    assert_eq!(sim.ticks(), ticks);
    assert!(
        sim.plugin_failures().is_empty(),
        "{:?}",
        sim.plugin_failures()
    );
    let mut view = SimulationView {
        enabled: sim.enabled(),
        ticks,
        has_clocks: sim.has_clocks(),
        steps: sim.steps(),
        ..Default::default()
    };
    let root = sim.view(&[]).ok_or("Missing root instance")?;
    for net in root.signal_nets() {
        let value = Arc::new(signal(net.value, net.width_mismatch));
        for &wire in net.wires {
            view.wires.insert(wire, value.clone());
        }
        for &(id, port) in net.ports {
            let value = if net.width_mismatch {
                let Some(raw) = root.port_value(id, port) else {
                    continue;
                };
                Arc::new(signal(raw, true))
            } else {
                value.clone()
            };
            view.ports.insert((id, port), value);
        }
    }
    for c in &project.main_circuit().circuit.components {
        let id = c.id;
        if c.kind == Kind::Probe
            && let Some(raw) = root.port_value(id, 0)
        {
            let mut probe = signal(raw, root.port_mismatch(id, 0));
            probe.text = probe_text(raw, c.radix);
            view.ports.insert((id, 0), Arc::new(probe));
        }
        if c.kind == Kind::Clock {
            view.clocks.insert(id);
        }
        if c.kind == Kind::Button {
            view.buttons
                .insert(id, root.input(id).is_some_and(|v| v.number() == Some(1)));
        } else if let Some(raw) = root.input(id) {
            view.inputs.insert(id, input_value(raw));
        }
        if c.kind.is_storage()
            && let Some(raw) = root.stored_value(id)
        {
            view.storage.insert(id, signal(raw, false));
        }
        if c.kind == Kind::Ram
            && let Some(memory) = root.memory_contents(id)
        {
            view.memories.insert(id, memory.clone());
        }
        if let Some(lights) = root.indicator(id) {
            view.indicators.insert(id, lights);
        }
    }
    for frame in root.plugin_frames() {
        let frame = frame?;
        view.plugin_graphics.insert(frame.id, frame.graphics.into());
        if let Some(image) = frame.raster {
            view.plugin_rasters.insert(frame.id, image);
        }
    }
    Ok(view)
}

pub struct Fixture {
    case: Case,
    project: Project,
    settings: Settings,
    view: SimulationView,
    bounds: RectF,
}

pub struct Scene {
    pub sink: SceneSink,
    pub viewport: RectF,
    pub ops: Vec<DrawOp>,
}

impl Fixture {
    /// Fit complete projects at integer zoom. Anchor benchmark crops to the
    /// upper left to keep peripherals in view as the camera zooms in.
    pub fn scene(&self, crop_zoom: Option<f32>) -> Scene {
        let zoom = crop_zoom.unwrap_or(match self.case {
            Case::Counter => 2.,
            Case::Symbol => 3.,
            _ => 1.,
        });
        let world = self.bounds;
        let size = if crop_zoom.is_some() {
            Vec2F::new(1280., 720.)
        } else {
            Vec2F::new(
                (world.width() * zoom).ceil(),
                (world.height() * zoom).ceil(),
            )
        };
        let origin = world.min.to_vec() * zoom;
        let viewport = RectF::from_min_size(PointF::new(origin.x.floor(), origin.y.floor()), size);
        let frame = Viewport {
            rect: viewport,
            camera: Camera {
                zoom,
                offset: -viewport.min.to_vec(),
            },
        };
        let sink = SceneSink::new(1.);
        let painter = sink.painter(viewport, &self.settings);
        drawing::background(
            &painter,
            &frame,
            self.settings.show_grid,
            self.settings.show_origin_marker,
        );
        self.draw(&sink, &frame);
        let ops = sink.take();
        if self.case == Case::Lumen && crop_zoom.is_none() {
            let mut rasters: Vec<_> = ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Image(op) => Some((op.image.width, op.image.height)),
                    _ => None,
                })
                .collect();
            rasters.sort_unstable();
            assert_eq!(
                rasters,
                [(160, 120), (480, 250)],
                "expected live Pixel Array and ANSI TTY"
            );
        }
        Scene {
            sink,
            viewport,
            ops,
        }
    }

    fn draw(&self, sink: &SceneSink, frame: &Viewport) {
        let painter = sink.painter(frame.rect, &self.settings);
        let definition = self.project.main_circuit();
        if self.case == Case::Symbol {
            let editor: Editor = Editor::new(self.project.clone(), self.settings);
            drawing::appearance(
                &painter,
                frame,
                &editor,
                &AppearanceEditor::default(),
                &definition.editable_appearance(),
                None,
            );
        } else {
            drawing::circuit(
                &painter,
                frame,
                &definition.circuit,
                &Default::default(),
                &self.view,
                &mut Default::default(),
                self.settings.editor_display(),
            );
        }
    }
}

#[derive(Debug)]
pub struct Metrics {
    pub exact: f64,
    pub within_four: f64,
    pub max: u8,
    pub mean: f64,
}

fn compare(a: &RgbaImage, b: &RgbaImage) -> Metrics {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut exact = 0u64;
    let mut within_four = 0u64;
    let mut max = 0;
    let mut sum = 0u64;
    for (a, b) in a.pixels().zip(b.pixels()) {
        let mut worst = 0;
        for i in 0..3 {
            let diff = a[i].abs_diff(b[i]);
            worst = worst.max(diff);
            sum += u64::from(diff);
        }
        max = max.max(worst);
        exact += u64::from(worst == 0 && a[3] == b[3]);
        within_four += u64::from(worst <= 4 && a[3].abs_diff(b[3]) <= 4);
    }
    let count = f64::from(a.width()) * f64::from(a.height());
    Metrics {
        exact: 100. * exact as f64 / count,
        within_four: 100. * within_four as f64 / count,
        max,
        mean: sum as f64 / (count * 3.),
    }
}

pub fn parity(gpu: &mut super::OffscreenContext, fixture: &Fixture) -> Result<Metrics> {
    parity_scene(
        gpu,
        fixture.scene(None),
        fixture.case.name(),
        RasterMode::Exact,
    )
}

/// CPU export always rasterizes text at the exact size. Live GPU replay uses
/// discrete text sizes and filters those glyphs into the destination.
pub fn parity_scene(
    gpu: &mut super::OffscreenContext,
    scene: Scene,
    name: &str,
    mode: RasterMode,
) -> Result<Metrics> {
    let Scene {
        sink,
        viewport,
        ops,
    } = scene;
    let frame = GpuBatcher::new().record(&sink, viewport, &ops, mode)?;
    let pixels = cpu::render(&sink, viewport, &ops)?;
    let cpu =
        RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.take_demultiplied()).unwrap();
    let wgpu = gpu.render_rgba(&frame)?;
    let dir = std::env::temp_dir().join(match mode {
        RasterMode::Exact => "slew-wgpu-check",
        RasterMode::Live => "slew-wgpu-step2-check",
    });
    fs::create_dir_all(&dir)?;
    cpu.save(dir.join(format!("{name}-cpu.png")))?;
    wgpu.save(dir.join(format!("{name}-wgpu.png")))?;
    let m = compare(&cpu, &wgpu);
    println!(
        "{name} {}x{} exact {:.4}% within ±4 {:.4}% max {} mean {:.5}",
        frame.width, frame.height, m.exact, m.within_four, m.max, m.mean
    );
    Ok(m)
}
