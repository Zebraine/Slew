//! Schemas for simulation arguments shared by the CLI and MCP.
use crate::simulation::{condition, memory::MAX_WORDS, run::MAX_TICKS, target};
use serde_json::{Value, json};
mod test_schema;
use test_schema::testbench;

pub(super) fn plugin_argument() -> Value {
    json!({"type":"string","maxLength":1024,"x-maxUtf8Bytes":1024,"default":"",
        "description":r#"Literal text. Keyboard actions require a JSON string encoding an InputEvent such as {"type":"key","key":"ArrowUp","pressed":true} (false to release) or {"type":"release_all"}. Use an exact declared key name. With keyboard.text true, also accept {"type":"text","text":"Hello"} (1–256 UTF-8 bytes, no NUL), {"type":"special","key":"Enter"} or {"type":"ctrl","key":"C"} (A–Z)."#})
}

fn id() -> Value {
    json!({"type":"integer","minimum":1,"maximum":u64::MAX})
}

fn name() -> Value {
    json!({"type":"string","minLength":1,"pattern":r"\S"})
}

fn path() -> Value {
    json!({"type":"array","maxItems":target::MAX_DEPTH,"items":{"oneOf":[id(),name()]},
        "description":"From the root, list subcircuit instance IDs, component agent_ids, exact trimmed labels or circuit names. Defaults to []."})
}

fn identity(schema: &mut Value) {
    let fields = &mut schema["properties"];
    fields["id"] = id();
    fields["agent_id"] = super::persistent_id('c');
    fields["label"] = name();
    schema["oneOf"] = json!([{"required":["id"]},{"required":["agent_id"]},{"required":["label"]}]);
}

fn signal() -> Value {
    let mut object = json!({"type":"object","additionalProperties":false,
        "properties":{"path":path(),"port":{"type":"integer","minimum":0,
        "description":"Zero-based. Defaults to the first output or port 0."}}});
    identity(&mut object);
    json!({"oneOf":[id(),name(),object],
        "description":"An ID, agent_id, exact trimmed label, absolute instance/label or target object. An explicit path overrides the default path."})
}

fn unsigned() -> Value {
    json!({"type":"integer","minimum":0,"maximum":u32::MAX})
}

fn literal(four_state: bool) -> Value {
    let binary = if four_state {
        "^(0b)?[01XE]{1,32}$"
    } else {
        "^(0b)?[01]{1,32}$"
    };
    json!({"oneOf":[unsigned(),{"type":"string","pattern":"^0x[0-9a-fA-F]{1,32}$"},{"type":"string","pattern":binary}]})
}

fn condition() -> Value {
    let children = json!({"type":"array","minItems":1,"maxItems":condition::MAX_PREDICATES,"items":{"$ref":"#/$defs/condition"}});
    let predicate = |ops: &[&str], value: Option<Value>| {
        let mut schema = json!({"type":"object","additionalProperties":false,"required":["target","op"],
            "properties":{"target":{"$ref":"#/$defs/signal"},"op":{"enum":ops}}});
        if let Some(value) = value {
            schema["properties"]["value"] = value;
            schema["required"] = json!(["target", "op", "value"]);
        }
        schema
    };
    json!({"oneOf":[
        predicate(&["eq","ne"],Some(literal(true))),
        predicate(&["lt","le","gt","ge"],Some(literal(false))),
        predicate(&["has_x","has_e","is_known","changed","rising","falling"],None),
        {"type":"object","additionalProperties":false,"required":["all"],"properties":{"all":children}},
        {"type":"object","additionalProperties":false,"required":["any"],"properties":{"any":children}}
    ]})
}

fn vcd() -> Value {
    json!({"type":"object","additionalProperties":false,"oneOf":[{"required":["output"]},{"required":["path"]}],
        "properties":{"path":{"type":"string","minLength":1,"description":"Alias for output."},"output":{"type":"string","minLength":1,"description":"New .vcd under --root, up to 16 MiB."},
        "signals":{"type":"array","minItems":1,"maxItems":target::MAX_WATCH,"items":{"$ref":"#/$defs/signal"},"description":"Defaults to watch."},
        "max_samples":{"type":"integer","minimum":1,"maximum":crate::simulation::vcd::MAX_SAMPLES,"description":"Includes the initial sample."}}})
}

fn memory_edit(schema: &mut Value) {
    let fields = &mut schema["properties"];
    fields["words"] =
        json!({"type":"array","items":literal(false),"minItems":1,"maxItems":MAX_WORDS});
    fields["fill"] = literal(false);
    fields["clear"] = json!({"const":true});
    fields["hex_path"] = json!({"type":"string","minLength":1,"description":"Replace the whole RAM from a v2.0 raw file under --root."});

    schema["allOf"] = json!([
        {"oneOf":[{"required":["words"]},{"required":["fill"]},{"required":["clear"]},{"required":["hex_path"]}]},
        {"if":{"required":["fill"]},"then":{"required":["count"]},"else":{"not":{"required":["count"]}}},
        {"if":{"required":["address"]},"then":{"anyOf":[{"required":["words"]},{"required":["fill"]}]}}
    ]);
}

pub(super) fn extend(tool: &str, schema: &mut Value) {
    match tool {
        "simulation_checkpoint" => {
            schema["properties"]["label"] = json!({"type":"string","maxLength":128});
        }
        "simulation_restore" | "simulation_fork" => {
            schema["properties"]["checkpoint"] =
                json!({"type":"string","description":"A checkpoint_id from this session."});
            if tool == "simulation_restore" {
                schema["required"] = json!(["session", "checkpoint"]);
            }
        }
        "simulation_truth_table" | "circuit_equivalence" => {
            use crate::simulation::combinational::{
                DEFAULT_LIMIT, DEFAULT_SAMPLES, MAX_ROWS, MAX_SAMPLES,
            };
            let circuit = json!({"oneOf":[id(),{"type":"string","minLength":1}],"description":"Circuit ID, circuit agent_id or exact name."});
            let vector = json!({"type":"object","additionalProperties":literal(true),"description":"Map input pin labels or decimal pin IDs to unsigned words or exact-width four-state strings."});
            let fields = &mut schema["properties"];
            fields["fixed_inputs"] = vector.clone();
            if tool == "simulation_truth_table" {
                fields["circuit"] = circuit;
                fields["vectors"] = json!({"type":"array","items":vector,"minItems":1,"maxItems":MAX_ROWS,"description":"Each vector supplies every free pin exactly once."});
                fields["limit"] = json!({"type":"integer","minimum":1,"maximum":MAX_ROWS,"default":DEFAULT_LIMIT,"description":"Maximum exhaustive rows. Explicit vectors ignore this cap."});
            } else {
                fields["circuit_a"] = circuit.clone();
                fields["circuit_b"] = circuit;
                fields["other_path"] = json!({"type":"string","minLength":1,"pattern":"[.]([Ll][Rr][Ss]|[Cc][Ii][Rr][Cc])$","description":"Second project under --root. Defaults to its main circuit."});
                fields["samples"] = json!({"type":"integer","minimum":1,"maximum":MAX_SAMPLES,"default":DEFAULT_SAMPLES});
                fields["seed"] =
                    json!({"type":"integer","minimum":0,"maximum":u64::MAX,"default":1});
                fields["four_state_corners"] = json!({"type":"boolean","default":true,"description":"Add all-X, all-E and single-pin X/E cases."});
                schema["anyOf"] = json!([{"required":["circuit_b"]},{"required":["other_path"]}]);
            }
        }
        "simulation_test" => testbench(schema),
        "simulation_batch" => test_schema::batch(schema),
        "simulation_set_input" => {
            identity(schema);
            schema["properties"]["value"] = unsigned();
            schema["properties"]["unknown"] = json!({"const":true});
            schema["anyOf"] = json!([{"required":["value"],"not":{"required":["unknown"]}},
                                     {"required":["unknown"],"not":{"required":["value"]}}]);
        }
        "simulation_state" | "simulation_run" => {
            schema["$defs"]["signal"] = signal();
            let fields = &mut schema["properties"];
            fields["path"] = path();
            fields["watch"] = json!({"type":"array","maxItems":target::MAX_WATCH,"items":{"$ref":"#/$defs/signal"},
                "description":"Returns only these signals with path, circuit, id, agent_id, label, kind, port, bits, binary, number, tone and stored for sequential components."});
            let summary = "Compact results contain session_id, main, root, path, circuit, enabled, limited, steps, ticks, pending_count, mode, engine, fallback_reason, failure and diagnostics.";
            if tool == "simulation_state" {
                schema["description"] = format!("{summary} With watch, adds watch. Otherwise returns the full state, with path and circuit for an explicit instance.").into();
                return;
            }
            fields["vcd"] = vcd();
            fields["ticks"] = json!({"type":"integer","minimum":0,"maximum":MAX_TICKS,
                "description":"Defaults to 1 or 1000000 with until. Zero requires until and checks only the current boundary."});
            fields["until"] = json!({"$ref":"#/$defs/condition",
                "description":"Check now and after every settled tick. Maximum 8 levels and 64 predicates. X/E patterns match exactly. Edges require one bit."});
            fields["include_state"] = json!({"type":"boolean","default":false,"description":"Include full root state under state."});
            fields["sample_every"] = json!({"type":"integer","minimum":1,"maximum":u64::MAX,
                "description":"Record each Nth advanced tick. Requires nonempty watch. At most 4096 samples and 65536 values per request."});
            schema["description"] = format!("{summary} Adds ticks_advanced, stop_reason (condition_matched, tick_limit or propagation_limit), matched_condition (until or null), watch or pins and probes, optional trace (tick and binary values in watch order) and optional state.").into();
            schema["$defs"]["condition"] = condition();
            schema["allOf"] = json!([
                {"if":{"required":["ticks"],"properties":{"ticks":{"const":0}}},"then":{"required":["until"]}},
                {"if":{"required":["sample_every"]},"then":{"required":["watch"],"properties":{"watch":{"minItems":1}}}}
            ]);
        }
        "simulation_memory_read" | "simulation_memory_write" => {
            identity(schema);
            let fields = &mut schema["properties"];
            fields["path"] = path();
            fields["address"] = json!({"type":"integer","minimum":0,"maximum":16777215,"description":"First word address, default 0."});
            fields["count"] = json!({"type":"integer","minimum":1,"maximum":MAX_WORDS});
            if tool == "simulation_memory_read" {
                fields["count"]["default"] = 1.into();
                schema["description"] = "Returns session_id, path, circuit, id, agent_id, label, kind, address_bits, data_bits, address, count, integer words, matching hex strings and nonzero (start, end_exclusive, count for the whole image).".into();
                return;
            }
            schema["description"] = "Returns session_id, path, circuit, id, agent_id, label, kind, enabled, pending_count, ticks and steps.".into();
            memory_edit(schema);
        }
        _ => {}
    }
}
