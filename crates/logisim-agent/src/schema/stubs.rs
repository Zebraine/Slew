use super::SDK;
use serde_json::Value;
use std::fmt::Write;

fn annotation(field: &Value) -> String {
    if let Some(options) = field["enum"].as_array() {
        let choices = options.iter().map(Value::to_string).collect::<Vec<_>>();
        return format!("Literal[{}]", choices.join(", "));
    }
    if let Some(value) = field["const"].as_bool() {
        return if value {
            "Literal[True]"
        } else {
            "Literal[False]"
        }
        .into();
    }
    if let Some(variants) = field["oneOf"].as_array() {
        let mut types: Vec<_> = variants.iter().map(annotation).collect();
        types.dedup();
        return types.join(" | ");
    }
    match field["type"].as_str().or_else(|| field["type"][0].as_str()) {
        Some("string") => "str",
        Some("integer") => "int",
        Some("boolean") => "bool",
        Some("object") => "Data",
        // Project patches include structured net lists and partition groups.
        Some("array")
            if field["items"]["oneOf"]
                .as_array()
                .is_some_and(|variants| variants.iter().all(|item| item["type"] == "object")) =>
        {
            "Sequence[Data]"
        }
        Some("array") => "Sequence[Any]",
        _ => "Any",
    }
    .into()
}

fn overloads(out: &mut String, tools: &[Value]) {
    for tool in tools {
        let schema = &tool["inputSchema"];
        let fields = schema["properties"].as_object().unwrap();
        write!(
            out,
            "    @overload\n    def call(self, tool: Literal[{}]",
            tool["name"]
        )
        .unwrap();
        if !fields.is_empty() {
            out.push_str(", *");
        }
        for (key, field) in fields {
            let required = schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|name| name == key);
            write!(out, ", {key}: {}", annotation(field)).unwrap();
            if !required {
                out.push_str(" = ...");
            }
        }
        out.push_str(") -> Data: ...\n");
    }
    out.push_str("    @overload\n");
}

// The bundled module keeps annotated fields and public signatures at module
// or class scope. Copy declarations only. Integration tests compare their ASTs
// with Python, so emitting a stub never needs an installed interpreter.
pub(super) fn render(tools: &[Value]) -> String {
    let mut out = String::from("from __future__ import annotations\nfrom typing import overload\n");
    let mut lines = SDK.lines().peekable();
    let mut agent = false;
    while let Some(line) = lines.next() {
        let item = line.strip_prefix("    ").unwrap_or(line);
        if let Some(signature) = item.strip_prefix("def ") {
            if signature.starts_with('_') && !signature.starts_with("__") {
                continue;
            }
            if agent && signature.starts_with("call(") {
                overloads(&mut out, tools);
            }
            out.push_str(line);
            while !out.ends_with(':') {
                out.push('\n');
                out.push_str(lines.next().expect("complete SDK signature"));
            }
            out.push_str(" ...\n");
        } else if line.starts_with("class ") {
            agent = line.starts_with("class Agent(");
            writeln!(out, "{line}").unwrap();
        } else if line == "@dataclass"
            || (item == "@classmethod" && lines.peek().is_some_and(|s| !s.contains("def _")))
            || (line.starts_with("from ") && !line.contains("__future__"))
            || (line.starts_with(char::is_uppercase) && line.contains(" = "))
            || (line.starts_with("    ")
                && item.starts_with(char::is_lowercase)
                && item
                    .split_once(": ")
                    .is_some_and(|(name, _)| !name.contains(' ')))
        {
            writeln!(out, "{line}").unwrap();
        }
    }
    out
}
