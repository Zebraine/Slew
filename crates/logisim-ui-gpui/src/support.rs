//! Small, read-only host for the example and headless circuit tests only.
use logisim_core::{Kind, Project};
use logisim_editor::{InputValue, SignalTone, SignalView, SimulationView};
use logisim_file::ProjectFormat;
use logisim_plugin::{Plugin, Registry};
use logisim_sim::{Bit, ProjectSimulator};
use std::{io::Read, path::Path, sync::Arc};

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > limit {
        return Err(format!("Oversized file {}", path.display()));
    }
    Ok(bytes)
}

pub fn load(path: &Path) -> Result<(Project, Registry), String> {
    let import = ProjectFormat::binding(path)
        .parse(&read(path, logisim_file::MAX_BYTES)?)
        .map_err(|e| e.to_string())?;
    if import.partial {
        return Err(import.warnings.join("\n"));
    }
    let project = import.document;
    let mut plugins = Registry::default();
    for dep in &project.plugin_sources {
        let components = project
            .circuits
            .iter()
            .flat_map(|d| &d.circuit.components)
            .filter_map(|c| c.plugin.as_ref())
            .filter(|c| c.plugin == dep.plugin && c.version == dep.version);
        let mut paths: Vec<_> = [&dep.path, &dep.fallback]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(Path::new)
            .collect();
        paths.sort_by_key(|p| p.is_absolute());
        let mut result = Err(format!("Missing dependency {}", dep.plugin));
        for file in paths {
            let file = path.parent().unwrap_or(Path::new(".")).join(file);
            result = read(&file, logisim_plugin::MAX_MODULE).and_then(|bytes| {
                Plugin::load_dependency(&bytes, &dep.plugin, &dep.version, components.clone())
            });
            if result.is_ok() {
                break;
            }
        }
        plugins.insert(result?)?;
    }
    Ok((project, plugins))
}

pub fn simulation(project: &Project, plugins: Registry) -> ProjectSimulator {
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(plugins);
    sim.synchronize(project, project.main);
    sim
}

pub fn snapshot(project: &Project, sim: &mut ProjectSimulator) -> SimulationView {
    sim.advance(100_000);
    assert!(sim.error().is_none() && !sim.limited());
    assert!(
        sim.plugin_failures().is_empty(),
        "{:?}",
        sim.plugin_failures()
    );
    let mut view = SimulationView {
        steps: sim.steps(),
        enabled: sim.enabled(),
        has_clocks: sim.has_clocks(),
        ..Default::default()
    };
    let root = sim.view(&[]).unwrap();
    for net in root.signal_nets() {
        let v = net.value;
        let tone = if net.width_mismatch {
            SignalTone::WidthMismatch
        } else if v.contains(Bit::Error) {
            SignalTone::Error
        } else if let Some(value) = v.number() {
            SignalTone::word(v.width(), value)
        } else {
            SignalTone::Unknown
        };
        let signal = Arc::new(SignalView {
            text: v.number().map_or_else(
                || v.binary(),
                |value| {
                    InputValue {
                        bits: v.width(),
                        value,
                        ..Default::default()
                    }
                    .text()
                },
            ),
            binary: v.binary(),
            tone,
        });
        for id in net.wires {
            view.wires.insert(*id, signal.clone());
        }
        for id in net.ports {
            view.ports.insert(*id, signal.clone());
        }
    }
    for c in &project.main_circuit().circuit.components {
        if c.kind == Kind::Clock {
            view.clocks.insert(c.id);
        }
        if c.kind == Kind::Button {
            view.buttons.insert(
                c.id,
                root.input(c.id).is_some_and(|v| v.number() == Some(1)),
            );
        } else if let Some(v) = root.input(c.id) {
            let mut input = InputValue {
                bits: v.width(),
                ..Default::default()
            };
            for bit in 0..v.width() {
                match v.bit(bit) {
                    Bit::One => input.value |= 1 << bit,
                    Bit::Unknown => input.unknown |= 1 << bit,
                    Bit::Error => input.error |= 1 << bit,
                    Bit::Zero => {}
                }
            }
            view.inputs.insert(c.id, input);
        }
        if let Some(graphics) = root.plugin_graphics(c.id) {
            view.plugin_graphics.insert(c.id, graphics.to_vec());
        }
        if let Some(raster) = root.plugin_raster(c.id) {
            view.plugin_rasters.insert(c.id, raster.clone());
        }
    }
    view
}
