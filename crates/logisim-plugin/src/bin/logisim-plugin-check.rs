//! Verify SDK-built artifacts with the host loader.
use logisim_plugin::{MAX_MODULE, Plugin};
use logisim_plugin_api::{Evaluation, Event, Signal, audio::Output, wall_clock::WallClockEvent};
use std::{ffi::OsStr, io::Read};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn load(path: &OsStr) -> Result<Plugin> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_MODULE as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(Plugin::load(&bytes)?)
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or("Usage: logisim-plugin-check MODULE")?;
    verify(&load(&path)?)
}

fn verify(plugin: &Plugin) -> Result<()> {
    for component in plugin.manifest().components() {
        let inputs = component
            .tool
            .ports
            .iter()
            .map(|p| Signal {
                width: p.width,
                value: 0,
                unknown: 0,
                error: 0,
            })
            .collect::<Vec<_>>();
        let request = Evaluation {
            tool: component.tool.id.clone(),
            properties: component.properties.clone(),
            inputs: inputs.clone(),
            state: vec![],
            event: Event::Reset,
        };
        let mut vm = plugin.instantiate(&component)?;
        let update = vm.evaluate(&component, request.clone())?;
        let mut previous = 0;
        let mut check_audio = |vm: &mut logisim_plugin::Instance, state: &[u8]| -> Result<()> {
            if let Some(Output::Events {
                latest_seq: latest,
                commands,
            }) = vm.audio_output(state, previous)?
            {
                // The decoder checks each command, sequence and the final cursor.
                println!(
                    "{}: {} audio commands through {latest}",
                    component.tool.id,
                    commands.len()
                );
                previous = latest;
                if vm.audio_output(state, previous)? != Some(Output::Unchanged(previous)) {
                    return Err("Expected unchanged audio for the latest sequence.".into());
                }
            }
            Ok(())
        };
        check_audio(&mut vm, &update.state)?;
        if let Some(binding) = plugin
            .wall_clock()
            .clocks
            .iter()
            .find(|c| c.tool == component.tool.id)
        {
            let mut clock = request;
            clock.state = update.state.clone();
            for unix_seconds in [0, 1] {
                clock.event = Event::Action {
                    id: binding.action.clone(),
                    argument: WallClockEvent { unix_seconds }.argument(),
                };
                clock.state = vm.evaluate(&component, clock.clone())?.state;
                check_audio(&mut vm, &clock.state)?;
            }
            println!(
                "{}: wall clock action {}",
                component.tool.id, binding.action
            );
        }
        if let Some(image) = vm.raster(&component, &update.state, None)? {
            assert_eq!(
                vm.raster(&component, &update.state, Some(&image))?
                    .as_deref(),
                Some(image.as_ref())
            );
            println!(
                "{}: raster {}×{}",
                component.tool.id, image.width, image.height
            );
        }
        println!(
            "{}: {} ports, {} static + {} runtime graphics",
            component.tool.id,
            component.tool.ports.len(),
            component.tool.graphics.len(),
            update.graphics.len()
        );
        if let Some(mut instance) = plugin.instantiate_stable(&component)? {
            if instance.contract().no_graphics {
                for (value, unknown, error) in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1)] {
                    let signals: Vec<_> = inputs
                        .iter()
                        .map(|signal| Signal {
                            width: signal.width,
                            value,
                            unknown,
                            error,
                        })
                        .collect();
                    let visual = instance.outputs(&signals, &update.state)?;
                    let headless = instance.outputs_headless(&signals, &update.state)?;
                    if visual.outputs != headless.outputs || !headless.graphics.is_empty() {
                        return Err(format!("{}: no_graphics mismatch", component.tool.id).into());
                    }
                }
                println!("{}: no_graphics verified", component.tool.id);
            }
            println!(
                "{}: stable transport = {}",
                component.tool.id,
                if instance.uses_linear_memory() {
                    "linear memory v1"
                } else {
                    "JSON"
                }
            );
        }
    }
    println!(
        "{} {}: ABI verified",
        plugin.manifest().id,
        plugin.manifest().version
    );
    Ok(())
}
