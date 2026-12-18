//! Offline projections of the live MCP, CLI and SDK interfaces. No interpreter required.
mod markdown;
mod stubs;
use crate::{Error, PROTOCOL, Result, Service, errors, mcp, native, policy};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::OsString, path::Path};

pub(crate) const SDK: &str = include_str!("../python/logisim_agent.py");

pub fn commands() -> Value {
    json!({
        "cli":"cli [--jobs N] — Send one JSON object or argument array per line. Keep the process open for session operations.",
        "project":"project create --path FILE.lrs [--main NAME] [--id-seed SEED] | project netlist|check|metrics --session ID [--circuit ID_OR_NAME]",
        "mcp":"mcp — Serve Model Context Protocol over stdio.",
        "test":"test --spec FILE.json [--jobs N] — Run a simulation test or batch with a project path in place of session. A failed assertion returns passed:false and exits unsuccessfully.",
        "lrs":"lrs inspect --input FILE [--output JSON] | lrs migrate --input OLD --output NEW",
        "schema":"schema [--format json|markdown|python-stubs] [--tool NAME] [--output FILE] — Export the Agent API. JSON is the default.",
        "sdk":"sdk python [--output FILE] — Export the bundled Python 3.10+ SDK.",
        "script":crate::script::usage(),
    })
}

fn catalog(filter: Option<&str>) -> Result<Value> {
    let mut data = mcp::tool_list();
    let tools = data["tools"].as_array_mut().unwrap();
    if let Some(name) = filter {
        tools.retain(|tool| tool["name"] == name);
        if tools.is_empty() {
            return Err(Error::new("unknown_tool", format!("Unknown tool: {name}")));
        }
    }
    let count = tools.len();
    data["tool_count"] = count.into();
    data["protocol"] = PROTOCOL.into();
    data["schema_version"] = 1.into();
    data["commands"] = commands();
    data["policies"] = policy::schemas();
    data["error_codes"] = json!(errors::CODES.iter().copied().collect::<BTreeMap<_, _>>());
    data.sort_all_objects();
    Ok(data)
}

pub enum Export {
    Data(Value),
    Text(String),
}

pub fn export(service: &Service, args: &[OsString]) -> Result<Export> {
    let (sdk, flags) = match args {
        [cmd, flags @ ..] if cmd == "schema" => (false, flags),
        [cmd, language, flags @ ..] if cmd == "sdk" && language == "python" => (true, flags),
        _ => return Err(Error::invalid("Use sdk python [--output FILE].")),
    };
    let (mut format, mut filter, mut output) = (None, None, None);
    for pair in flags.chunks(2) {
        let [key, value] = pair else {
            return Err(Error::invalid("Expected an option value."));
        };
        let word = value
            .to_str()
            .filter(|s| !s.is_empty() && !s.starts_with("--"))
            .ok_or_else(|| Error::invalid("Expected a nonempty UTF-8 option value."))?;
        match key.to_str() {
            Some("--output") if output.is_none() => output = Some(Path::new(word)),
            Some("--format") if !sdk && format.is_none() => format = Some(word),
            Some("--tool") if !sdk && filter.is_none() => filter = Some(word),
            _ => return Err(Error::invalid("Unknown or duplicate export option.")),
        }
    }
    let text = if sdk {
        SDK.to_owned()
    } else {
        let data = catalog(filter)?;
        match format.unwrap_or("json") {
            "json" if output.is_none() => return Ok(Export::Data(data)),
            "json" => serde_json::to_string_pretty(&data).map_err(Error::invalid)? + "\n",
            "markdown" => markdown::render(&data),
            "python-stubs" => stubs::render(data["tools"].as_array().unwrap()),
            _ => return Err(Error::invalid("Expected json, markdown or python-stubs.")),
        }
    };
    match output {
        None => Ok(Export::Text(text)),
        Some(path) => {
            native::write_new(&service.output_path(path, None)?, text.as_bytes()).map(Export::Data)
        }
    }
}
