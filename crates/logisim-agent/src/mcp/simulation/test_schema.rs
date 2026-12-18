use super::*;
use crate::simulation::testbench::MAX_STEPS;
use serde_json::{Value, json};

fn operation(key: &str, payload: Value) -> Value {
    json!({"type":"object","additionalProperties":false,"required":[key],"properties":{(key):payload}})
}

fn args(required: &[&str], properties: Value) -> Value {
    json!({"type":"object","additionalProperties":false,"required":required,"properties":properties})
}

pub(super) fn testbench(schema: &mut Value) {
    let mut component = signal();
    component["oneOf"][2]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("port");
    let target = json!({"$ref":"#/$defs/component"});
    let mut input = args(
        &["target"],
        json!({"target":target,"value":unsigned(),"unknown":{"const":true}}),
    );
    input["oneOf"] = json!([{"required":["value"]},{"required":["unknown"]}]);
    let plugin = args(
        &["target", "action"],
        json!({"target":target,"action":name(),"argument":{"type":"string","maxLength":1024,"x-maxUtf8Bytes":1024,"description":"Keyboard input requires a JSON-encoded InputEvent."}}),
    );
    let address = json!({"type":"integer","minimum":0,"maximum":16777215});
    let mut write = args(
        &["target"],
        json!({"target":target,"address":address,"count":{"type":"integer","minimum":1,"maximum":MAX_WORDS}}),
    );
    memory_edit(&mut write);
    let setup = json!({"oneOf":[operation("set_input",input),operation("plugin_action",plugin),operation("memory_write",write.clone())]});
    let mut image = args(
        &["ram"],
        json!({"ram":target,"address":address,"count":{"type":"integer","minimum":1,"maximum":MAX_WORDS}}),
    );
    memory_edit(&mut image);
    let count = args(
        &[],
        json!({"count":{"type":"integer","minimum":1,"maximum":MAX_TICKS,"default":1}}),
    );
    let empty = args(&[], json!({}));
    let mut run = args(
        &["ticks"],
        json!({"ticks":{"type":"integer","minimum":0,"maximum":MAX_TICKS},"until":{"$ref":"#/$defs/condition"}}),
    );
    run["anyOf"] = json!([{"required":["until"]},{"properties":{"ticks":{"minimum":1}}}]);
    let message = json!({"type":"string"});
    let assert_memory = args(
        &["target", "words"],
        json!({"target":target,"address":address,"words":write["properties"]["words"],"message":message}),
    );
    let mut assertions = condition()["oneOf"].as_array().unwrap()[..3].to_vec();
    for assertion in &mut assertions {
        assertion["properties"]["message"] = message.clone();
    }
    assertions[2]["properties"]["op"]["enum"] = json!(["has_x", "has_e", "is_known"]);
    let step = json!({"oneOf":[{"$ref":"#/$defs/setup"},operation("step",count.clone()),operation("tick",count),
        operation("reset",empty.clone()),operation("settle",empty),operation("run",run),
        operation("assert",json!({"oneOf":assertions})),operation("assert_memory",assert_memory)]});
    schema["$defs"] = json!({"signal":signal(),"condition":condition(),"component":component,"setup":setup,"step":step});
    let fields = &mut schema["properties"];
    fields["mode"] = json!({"enum":["auto","stable","event"],"default":"auto"});
    fields["reset"] = json!({"type":"boolean","default":true,"description":"Reset the fresh simulator before setup."});
    fields["auto_settle"] = json!({"type":"boolean","default":true,"description":"Use false to propagate stimuli manually with step and settle after setup."});
    fields["setup"] = json!({"type":"array","items":{"oneOf":[{"$ref":"#/$defs/setup"},image]},"maxItems":MAX_STEPS});
    fields["steps"] =
        json!({"type":"array","minItems":1,"items":{"$ref":"#/$defs/step"},"maxItems":MAX_STEPS});
    fields["watch"] =
        json!({"type":"array","items":{"$ref":"#/$defs/signal"},"maxItems":target::MAX_WATCH});
    fields["vcd"] = vcd();
    schema["required"] = json!(["session", "steps"]);
    schema["description"]="Up to 4096 operations including setup and 1000000 requested ticks plus event batches. Stops on the first assertion failure, with its zero-based index and the last 16 watch samples.".into();
}

pub(super) fn batch(schema: &mut Value) {
    use crate::simulation::batch::{MAX_CASES, MAX_JOBS};
    testbench(schema);
    let fields = &mut schema["properties"];
    fields["checkpoint"] = json!({"type":"string","description":"Fork a settled checkpoint in this session. It selects both circuit and mode."});
    fields["reset"] = json!({"type":"boolean","description":"Defaults to true for fresh cases and false for checkpoint cases."});
    fields["mode"].as_object_mut().unwrap().remove("default");
    let pinned = json!({"not":{"required":["checkpoint"],"anyOf":[{"required":["circuit"]},{"required":["mode"]}]}});
    let mut case = args(&["steps"], fields.clone());
    case["properties"]
        .as_object_mut()
        .unwrap()
        .remove("session");
    case["properties"]["name"] = json!({"type":"string","maxLength":128});
    case["allOf"] = json!([pinned]);
    for key in ["setup", "steps", "vcd"] {
        fields.as_object_mut().unwrap().remove(key);
    }
    fields["cases"] = json!({"type":"array","items":case,"minItems":1,"maxItems":MAX_CASES});
    fields["jobs"] = json!({"type":"integer","minimum":1,"maximum":MAX_JOBS});
    fields["fail_fast"] = json!({"type":"boolean","default":false});
    schema["allOf"] = json!([pinned,{"if":{"required":["checkpoint"]},"then":{"properties":{"cases":{"items":{"not":{"anyOf":[{"required":["circuit"]},{"required":["mode"]}]}}}}}}]);
    schema["required"] = json!(["session", "cases"]);
    schema["description"]="Cases inherit defaults and can override a checkpoint. Each VCD requires a unique destination. Results follow input order.".into();
}
