//! Example dynamic library: geometry, ports, editable properties, actions and behavior.
mod catalog;
pub use catalog::metadata as catalog_metadata;
mod graphics;
mod presentation;
pub use presentation::metadata as ui_metadata;
#[cfg(feature = "host-check")]
pub mod migrate;
mod register_state;
mod stable;
pub use stable::frame as handle_stable_frame;
#[cfg(test)]
mod tests;
use slew_core::Value;
use slew_course::RegisterFile;
use slew_plugin_api::*;
slew_plugin_sdk::export_plugin!(
    handle,
    catalog_meta = catalog_metadata,
    stable_with_flags = handle_stable_frame,
    presentation = ui_metadata
);

pub fn handle(request: Request) -> Response {
    match request {
        Request::Describe => Response::Manifest(graphics::manifest().clone()),
        Request::StableContract(config) => stable::contract(config)
            .map(Response::StableContract)
            .unwrap_or_else(Response::Error),
        Request::StableOutputs(request) => stable::outputs(request)
            .map(Response::StableOutputs)
            .unwrap_or_else(Response::Error),
        Request::StableTransition(request) => stable::transition(request)
            .map(Response::StableTransition)
            .unwrap_or_else(Response::Error),
        Request::Evaluate(request) => match evaluate(request) {
            Ok(update) => Response::Update(update),
            Err(e) => Response::Error(e),
        },
    }
}
fn evaluate(request: Evaluation) -> Result<Update, String> {
    let manifest = graphics::manifest();
    let tool = manifest
        .tools
        .iter()
        .find(|t| t.id == request.tool)
        .ok_or("Unknown tool")?;
    tool.validate_evaluation(&request)?;
    let inputs: Vec<_> = request.inputs.iter().copied().map(Value::from).collect();
    let mut update = Update {
        outputs: request.inputs.clone(),
        state: vec![],
        graphics: vec![],
    };
    if request.tool == "riscv-probe" {
        update.graphics = graphics::probe(inputs[0]);
        return Ok(update);
    }
    let mut file = if matches!(request.event, Event::Reset) {
        RegisterFile::default()
    } else {
        register_state::decode(&request.state)?
    };
    if let Event::Action { id, argument } = &request.event {
        if id != "write" {
            return Err("Unknown action".into());
        }
        if let Some(image) = argument.strip_prefix("image ") {
            let words = image
                .split_whitespace()
                .map(|word| u32::from_str_radix(word, 16).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            let words: [u32; 32] = words
                .try_into()
                .map_err(|_| "Expected exactly 32 register words.")?;
            for (address, value) in words.into_iter().enumerate().skip(1) {
                file.poke(address as u8, value);
            }
        } else {
            let fields: Vec<_> = argument.split_whitespace().collect();
            if fields.len() != 2 {
                return Err("Enter a decimal address and a hexadecimal word.".into());
            }
            let address = fields[0].parse::<u8>().map_err(|e| e.to_string())?;
            let word = u32::from_str_radix(fields[1].trim_start_matches("0x"), 16)
                .map_err(|e| e.to_string())?;
            if !file.poke(address, word) {
                return Err("Write address must be 1–31.".into());
            }
        }
    }
    let outputs = file.evaluate(
        register_state::trigger(&request.properties),
        &inputs
            .try_into()
            .map_err(|_| "Invalid register-file ports")?,
    );
    for (i, v) in outputs.into_iter().enumerate() {
        update.outputs[i] = Signal::from(v);
    }
    update.state = register_state::encode(&file);
    update.graphics = graphics::register_words(file.words());
    Ok(update)
}
