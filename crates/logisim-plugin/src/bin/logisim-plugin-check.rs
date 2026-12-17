//! Verify SDK-built artifacts with the host loader.
use logisim_plugin::{MAX_MODULE, Plugin};
use logisim_plugin_api::{Evaluation, Event, Signal};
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
            .collect();
        let request = Evaluation {
            tool: component.tool.id.clone(),
            properties: component.properties.clone(),
            inputs,
            state: vec![],
            event: Event::Reset,
        };
        let mut vm = plugin.instantiate(&component)?;
        let update = vm.evaluate(&component, request)?;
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
        if let Some(instance) = plugin.instantiate_stable(&component)? {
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
