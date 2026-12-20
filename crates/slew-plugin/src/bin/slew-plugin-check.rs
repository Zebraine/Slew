//! Verify SDK-built artifacts with the host loader.
use slew_plugin::{MAX_MODULE, Plugin};
use slew_plugin_api::{Signal, audio::Output, wall_clock::WallClockEvent};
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
        .ok_or("Usage: slew-plugin-check MODULE")?;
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
        let mut vm = plugin.instantiate_stable(&component)?;
        let update = vm.reset(&inputs)?;
        let mut previous = 0;
        let mut check_audio = |vm: &mut slew_plugin::StableInstance, state: &[u8]| -> Result<()> {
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
        let mut state = update.state;
        if let Some(binding) = plugin
            .wall_clock()
            .clocks
            .iter()
            .find(|c| c.tool == component.tool.id)
        {
            for unix_seconds in [0, 1] {
                state = vm
                    .action(
                        &inputs,
                        &state,
                        binding.action.clone(),
                        WallClockEvent { unix_seconds }.argument(),
                    )?
                    .state;
                check_audio(&mut vm, &state)?;
            }
            println!(
                "{}: wall clock action {}",
                component.tool.id, binding.action
            );
        }
        if let Some(image) = vm.raster(&state, None)? {
            assert_eq!(
                vm.raster(&state, Some(&image))?.as_deref(),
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
        let next = vm.transition(&inputs, &state)?;
        check_audio(&mut vm, &next.state)?;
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
            let visual = vm.outputs(&signals, &next.state)?;
            let headless = vm.outputs_headless(&signals, &next.state)?;
            if visual.outputs != headless.outputs || !headless.graphics.is_empty() {
                return Err(format!("{}: headless outputs mismatch", component.tool.id).into());
            }
        }
        println!(
            "{}: stable transport = {}",
            component.tool.id,
            if vm.uses_linear_memory() {
                "linear memory v1"
            } else {
                "JSON"
            }
        );
    }
    println!(
        "{} {}: ABI verified",
        plugin.manifest().id,
        plugin.manifest().version
    );
    Ok(())
}
