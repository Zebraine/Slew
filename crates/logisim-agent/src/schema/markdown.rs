use serde_json::Value;
use std::fmt::Write;

fn kind(field: &Value) -> String {
    if let Some(choices) = field["enum"].as_array() {
        return choices
            .iter()
            .map(|v| format!("`{}`", v.as_str().unwrap()))
            .collect::<Vec<_>>()
            .join(", ");
    }
    if let Some(choices) = field["oneOf"].as_array() {
        return choices.iter().map(kind).collect::<Vec<_>>().join(" or ");
    }
    if let Some(value) = field.get("const") {
        return format!("`{value}`");
    }
    let mut name = if let Some(types) = field["type"].as_array() {
        types
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" or ")
    } else {
        field["type"]
            .as_str()
            .or_else(|| field["$ref"].as_str()?.rsplit('/').next())
            .unwrap_or("value")
            .into()
    };
    if let (Some(min), Some(max)) = (field.get("minimum"), field.get("maximum")) {
        write!(name, " ({min}–{max})").unwrap();
    }
    name
}

fn table(out: &mut String, schema: &Value) {
    let fields = schema["properties"].as_object().unwrap();
    if fields.is_empty() {
        out.push_str("No arguments.\n\n");
        return;
    }
    out.push_str("| Parameter | Type or choices | Required | Default | Description |\n| --- | --- | --- | --- | --- |\n");
    for (key, field) in fields {
        let required = schema["required"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|k| k == key));
        let default = field
            .get("default")
            .map_or_else(|| "—".into(), |d| format!("`{d}`"));
        let description = field["description"]
            .as_str()
            .unwrap_or("")
            .replace('|', "\\|")
            .replace('\n', " ");
        writeln!(
            out,
            "| `{key}` | {} | {} | {default} | {description} |",
            kind(field),
            if required { "Yes" } else { "No" }
        )
        .unwrap();
    }
    out.push('\n');
}

pub(super) fn render(data: &Value) -> String {
    let mut out = format!(
        "# Logisim Agent API\n\nProtocol {} · Schema {} · {} tools\n\n## Commands\n\n",
        data["protocol"], data["schema_version"], data["tool_count"]
    );
    out.push_str(
        "Place `--root DIR`, `--wasm-cache DIR` and `--memory-limit-mib N` before the command.\n\n",
    );
    for usage in data["commands"].as_object().unwrap().values() {
        let text = usage.as_str().unwrap();
        if let Some((command, description)) = text.split_once(" — ") {
            writeln!(out, "- `logisim-agent {command}` — {description}").unwrap();
        } else {
            writeln!(out, "- `logisim-agent {text}`").unwrap();
        }
    }
    out.push_str("\n## Tools\n\nRequired marks unconditional fields. Use the JSON schema for alternative selectors, nested objects and conditional constraints.\n\n");
    let mut last = "";
    for tool in data["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let group = match name.split('_').next().unwrap() {
            "settings" => "Settings",
            "plugin" => "Plugins",
            "project" => "Projects",
            _ => "Simulation and verification",
        };
        if last != group {
            writeln!(out, "### {group}\n").unwrap();
            last = group;
        }
        writeln!(
            out,
            "#### `{name}`\n\n{}\n",
            tool["description"].as_str().unwrap()
        )
        .unwrap();
        let schema = &tool["inputSchema"];
        if let Some(summary) = schema["description"].as_str() {
            writeln!(out, "{summary}\n").unwrap();
        }
        table(&mut out, schema);
        if name == "project_patch" {
            for op in schema["properties"]["ops"]["items"]["oneOf"]
                .as_array()
                .unwrap()
            {
                writeln!(
                    out,
                    "##### `{}`\n",
                    op["properties"]["op"]["const"].as_str().unwrap()
                )
                .unwrap();
                if let Some(description) = op["description"].as_str() {
                    writeln!(out, "{description}\n").unwrap();
                }
                table(&mut out, op);
            }
        }
    }
    out.push_str("## Authoring policies\n\n");
    for name in ["AuthoringPolicy", "RoutingPolicy", "SubcircuitPolicy"] {
        writeln!(out, "### {name}\n").unwrap();
        table(&mut out, &data["policies"][name]);
    }
    out.push_str("## Error codes\n\n| Code | Meaning |\n| --- | --- |\n");
    for (code, description) in data["error_codes"].as_object().unwrap() {
        writeln!(out, "| `{code}` | {} |", description.as_str().unwrap()).unwrap();
    }
    out
}
