//! MCP stdio transport. Only requests with a JSON-RPC ID can perform an operation.
pub(crate) mod router;
mod simulation;
use crate::{Error, Request, Service, envelope, io};
use router::Router;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

const REVISION: &str = "2025-11-25";
const SUPPORTED: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", REVISION];

#[derive(Clone, Copy)]
enum Effect {
    ReadOnly,
    Additive { idempotent: bool },
    Modifies { idempotent: bool },
}

impl Effect {
    fn annotations(self) -> Value {
        let idempotent = match self {
            Self::ReadOnly => true,
            Self::Additive { idempotent } | Self::Modifies { idempotent } => idempotent,
        };
        json!({"readOnlyHint":matches!(self,Self::ReadOnly),
               "destructiveHint":matches!(self,Self::Modifies {..}),
               "idempotentHint":idempotent,"openWorldHint":false})
    }
}

const TOOLS: [(&str, &str, Effect); 34] = [
    (
        "plugin_catalog",
        "Inspect a Wasm manifest, tool ports, actions, keyboard bindings (action, keys and optional text input) and document property schemas.",
        Effect::ReadOnly,
    ),
    (
        "settings_catalog",
        "List portable v19 preference keys, defaults and allowed values.",
        Effect::ReadOnly,
    ),
    (
        "settings_get",
        "Read preferences and the SHA-256 of an explicit configuration file.",
        Effect::ReadOnly,
    ),
    (
        "settings_patch",
        "Validate a batch of portable preference edits. Set dry_run to false to commit.",
        Effect::Modifies { idempotent: true },
    ),
    (
        "project_catalog",
        "List component kinds, accepted aliases and writable property schemas. No session is required.",
        Effect::ReadOnly,
    ),
    (
        "project_create",
        "Start an unsaved native project. Supply id_seed for reproducible document IDs. Use project_save to publish.",
        Effect::Additive { idempotent: false },
    ),
    (
        "project_open",
        "Read a circuit file into a session owned by this connection.",
        Effect::Additive { idempotent: false },
    ),
    (
        "project_netlist",
        "Read logical nets, ports, splitter bit aliases, clocks and hierarchy for all circuits or one selected definition.",
        Effect::ReadOnly,
    ),
    (
        "project_metrics",
        "Measure wire length, crossings, junctions, tunnels and longest nets for one definition or all project definitions.",
        Effect::ReadOnly,
    ),
    (
        "project_check",
        "Check hierarchy, electrical rules, combinational feedback and Wasm dependencies without simulation. Returns ok, summary and diagnostics.",
        Effect::ReadOnly,
    ),
    (
        "project_snapshot",
        "Read circuit definitions, component bounds and named ports, wires and interfaces.",
        Effect::ReadOnly,
    ),
    (
        "project_patch",
        "Preview or apply an atomic batch. Place components with layout_circuit. Route named ports with connect_ports, connect_net or policy-driven route_nets. Extract components with extract_subcircuit or auto_partition and style symbols with set_appearance or reset_appearance. Bind aliases on extract_subcircuit, add_circuit, add_component or add_plugin for later operations in this batch only. Use project_save to write it.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "project_save",
        "Atomically save the session to its source file. Checks the source SHA-256 and makes a one-generation backup by default.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "project_convert",
        "Write a verified project copy as .lrs or .circ. Replacing a target requires its SHA-256. The session remains bound to its source.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "project_close",
        "Release the project and its simulation snapshot.",
        Effect::Modifies { idempotent: true },
    ),
    (
        "simulation_open",
        "Open main or a named circuit. Selecting a different circuit starts a new simulation. Otherwise retain the active root and mode.",
        Effect::Additive { idempotent: true },
    ),
    (
        "simulation_checkpoint",
        "Save the settled simulation in this session. Retain up to 32 checkpoints and 64 MiB of estimated private state.",
        Effect::Additive { idempotent: false },
    ),
    (
        "simulation_restore",
        "Replace the current simulation state with a saved checkpoint. The checkpoint remains available.",
        Effect::Modifies { idempotent: true },
    ),
    (
        "simulation_fork",
        "Start an independent session from a saved checkpoint or the currently settled simulation.",
        Effect::Additive { idempotent: false },
    ),
    (
        "simulation_state",
        "Read full state at the root or an instance path. Supply watch for a compact projection in request order.",
        Effect::ReadOnly,
    ),
    (
        "simulation_set_input",
        "Set a root Pin, Button, Switch or DipSwitch input by id, agent_id or label. Enabled propagation settles immediately.",
        Effect::Modifies { idempotent: true },
    ),
    (
        "simulation_plugin_action",
        "Invoke a declared action on a root plugin instance by id or agent_id. For keyboard input, check tool.keyboard.action, tool.keyboard.keys and tool.keyboard.text in project_snapshot or plugin_catalog. Returns changed and the full simulation state.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_settle",
        "Finish pending propagation without advancing the clock.",
        Effect::Modifies { idempotent: true },
    ),
    (
        "simulation_step",
        "Execute one event propagation batch, including when paused.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_tick",
        "Advance one tick in a settled hierarchy containing a clock, then settle.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_test",
        "Run isolated setup and declarative steps on a fresh simulator. Returns pass counts, first failure with recent trace, final watch and optional create-only VCD.",
        Effect::Additive { idempotent: false },
    ),
    (
        "simulation_batch",
        "Run isolated fresh or checkpoint-based tests in parallel. Results follow input order. Each case can create a separate VCD.",
        Effect::Additive { idempotent: false },
    ),
    (
        "simulation_run",
        "Run settled clock ticks until a bound or condition. Returns counters, stop_reason, matched_condition and watch or pins and probes. Optional trace and full root state.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_memory_read",
        "Inspect RAM or ROM in one instance. Returns words, hex, address_bits, data_bits and a nonzero range summary.",
        Effect::ReadOnly,
    ),
    (
        "simulation_memory_write",
        "Edit instance RAM or load a v2.0 raw image. Settles when enabled. ROM is read-only. Leaves the document unchanged.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_reset",
        "Reset the session simulation and settle its initial signals.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_set_enabled",
        "Pause automatic propagation or resume and drain pending work.",
        Effect::Modifies { idempotent: false },
    ),
    (
        "simulation_truth_table",
        "Evaluate a pure combinational circuit on explicit four-state vectors or a bounded exhaustive binary sweep. Returns pins and input/output rows without changing the session.",
        Effect::ReadOnly,
    ),
    (
        "circuit_equivalence",
        "Compare pure circuits by exact four-state outputs. Exhaust all binary assignments through 16 free bits, otherwise use deterministic samples. Returns the first counterexample on mismatch.",
        Effect::ReadOnly,
    ),
];

fn persistent_id(prefix: char) -> Value {
    json!({"type":"string","pattern":format!("^{prefix}-[0-9a-f]{{32}}$")})
}

fn alternatives(keys: &[&str]) -> Value {
    keys.iter().map(|key| json!({"required":[key]})).collect()
}

fn project_operations() -> Value {
    let id = json!({"type":"integer","minimum":1});
    let point = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":-1000000,"maximum":1000000}});
    let properties = json!({"type":"object","description":"Use project_catalog or the component snapshot's property_schema for allowed fields and values."});
    let alias = json!({"type":"string","pattern":"^[A-Za-z0-9_.-]{1,64}$"});
    let scope = alternatives(&["circuit", "circuit_alias"]);
    let target = alternatives(&["id", "agent_id", "alias"]);
    let pin = json!({
        "type":"object","additionalProperties":false,
        "description":"Identify one Pin. A label must be unique among Pins in this circuit.",
        "oneOf":alternatives(&["id","agent_id","alias","label"]),
        "properties":{"id":id,"agent_id":persistent_id('c'),"alias":alias,
            "label":{"type":"string","minLength":1}}
    });
    let mut endpoint = pin.clone();
    endpoint["description"] =
        "Select one component in this circuit and one port from project_snapshot.".into();
    endpoint["required"] = json!(["port"]);
    endpoint["properties"]["label"]["description"] = "Exact unique component label.".into();
    endpoint["properties"]["port"] = json!({"oneOf":[{"type":"integer","minimum":0},{"type":"string","minLength":1}],
        "description":"Zero-based index or port name. Exact match first, then unique ASCII case-insensitive match."});
    let coordinate = json!({"type":"integer","minimum":0,"maximum":2000,"multipleOf":10});
    let placement = json!({"type":"object","additionalProperties":false,"required":["pin"],
        "properties":{"pin":pin,"side":{"enum":["west","east","north","south"]},"offset":coordinate,
            "position":{"type":"array","minItems":2,"maxItems":2,"items":coordinate}},
        "oneOf":[{"required":["side"],"not":{"required":["position"]}},
                 {"required":["position"],"not":{"anyOf":alternatives(&["side","offset"])}}]});
    let routing = &["fallback", "tunnel_name", "style"][..];
    let components = json!({"type":"array","minItems":1,"uniqueItems":true,
                    "items":{"type":"object","additionalProperties":false,"oneOf":target,
                        "properties":{"id":id,"agent_id":persistent_id('c'),"alias":alias}}});
    let mut grid = point.clone();
    grid["items"]["multipleOf"] = 10.into();
    let endpoints = json!({"type":"array","minItems":2,"maxItems":64,"items":endpoint});
    let policies = crate::policy::schemas();
    let mut variants = Vec::new();
    for (op, required, optional, reference) in [
        (
            "add_component",
            &["kind", "position"][..],
            &[
                "properties",
                "circuit_id",
                "circuit_agent_id",
                "circuit_target_alias",
                "alias",
            ][..],
            None,
        ),
        ("move_component", &["position"], &["circuit"], Some('c')),
        ("update_component", &["properties"], &["circuit"], Some('c')),
        ("remove_component", &[], &["circuit"], Some('c')),
        ("add_wire", &["from", "to"], &[], None),
        ("connect_ports", &["from", "to"], routing, None),
        ("connect_net", &["endpoints"], routing, None),
        (
            "layout_circuit",
            &[],
            &[
                "nets",
                "pinned",
                "origin",
                "column_gap",
                "row_gap",
                "place_single_fanout_constants",
                "clear_wires",
            ],
            None,
        ),
        ("route_nets", &["nets"], &["policy"], None),
        (
            "auto_partition",
            &[],
            &["groups", "policy", "name_prefix"],
            None,
        ),
        ("remove_wire", &[], &["circuit"], Some('w')),
        ("add_circuit", &["name"], &["alias"], None),
        ("rename_circuit", &["name"], &["circuit"], Some('k')),
        ("remove_circuit", &[], &["circuit"], Some('k')),
        ("set_main_circuit", &[], &["circuit"], Some('k')),
        (
            "set_appearance",
            &[],
            &[
                "width",
                "height",
                "title",
                "fill",
                "stroke",
                "pin_labels",
                "ports",
            ],
            Some('k'),
        ),
        ("reset_appearance", &[], &[], Some('k')),
        (
            "extract_subcircuit",
            &["name", "components"],
            &["alias", "instance_alias", "position", "fallback"],
            None,
        ),
    ] {
        let mut fields = json!({"op":{"const":op}});
        for &key in required.iter().chain(optional) {
            fields[key] = match key {
                "circuit" | "circuit_id" => id.clone(),
                "alias" | "instance_alias" | "circuit_target_alias" => alias.clone(),
                "components" => components.clone(),
                "position" if op == "extract_subcircuit" => grid.clone(),
                "policy" if op == "route_nets" => policies["RoutingPolicy"].clone(),
                "policy" => policies["AuthoringPolicy"].clone(),
                "name_prefix" => json!({"type":"string","minLength":1,"default":"Block"}),
                "groups" => {
                    json!({"type":"array","minItems":1,"description":"Disjoint groups of components. Omit to cluster eligible logic under the subcircuit policy.",
                    "items":{"type":"object","additionalProperties":false,"required":["name","components"],
                        "properties":{"name":{"type":"string","minLength":1},"components":components,
                            "alias":alias,"instance_alias":alias,"position":grid}}})
                }
                "nets" if op == "layout_circuit" => {
                    json!({"type":"array","items":endpoints,"description":"Explicit endpoint lists replace inferred connectivity."})
                }
                "pinned" => json!({"type":"array","uniqueItems":true,"items":components["items"]}),
                "origin" => {
                    let mut p = grid.clone();
                    p["default"] = json!([40, 40]);
                    p
                }
                "column_gap" | "row_gap" => {
                    json!({"type":"integer","minimum":20,"maximum":1000,"multipleOf":10,"default":if key=="column_gap" {100} else {60}})
                }
                "place_single_fanout_constants" | "clear_wires" => {
                    json!({"type":"boolean","default":key=="place_single_fanout_constants"})
                }
                "nets" => json!({"type":"array","minItems":1,
                    "items":{"type":"object","additionalProperties":false,"required":["endpoints"],
                        "properties":{"endpoints":endpoints,"name":{"type":"string","description":"Preferred tunnel label. Conflicts receive a numeric suffix."},
                            "style":{"type":"string","enum":["auto","wire","tunnel"],"default":"auto"}}}}),
                "circuit_agent_id" => persistent_id('k'),
                "from" | "to" if op == "connect_ports" => endpoint.clone(),
                "endpoints" => endpoints.clone(),
                "fallback" => json!({"type":"string","enum":["error","tunnel"],"default":"error",
                    "description":"If the wire tree is blocked, fail the batch or try labeled tunnel stubs."}),
                "style" => json!({"type":"string","enum":["auto","tunnel"],"default":"auto",
                    "description":"Use tunnel to request stubs without attempting direct wiring."}),
                "tunnel_name" => {
                    json!({"type":"string","minLength":1,"maxLength":64,"pattern":"\\S",
                    "description":"Fresh tunnel label with fallback tunnel. Defaults to the first unused net_N."})
                }
                "position" | "from" | "to" => point.clone(),
                "width" | "height" => {
                    json!({"type":"integer","minimum":20,"maximum":2000,"multipleOf":10})
                }
                "title" => {
                    json!({"type":"string","description":"Defaults to the circuit name. An empty title omits the text."})
                }
                "fill" | "stroke" => {
                    json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":0,"maximum":255}})
                }
                "pin_labels" => json!({"type":"boolean","default":true}),
                "ports" => json!({"type":"array","items":placement}),
                "properties" => properties.clone(),
                "kind" => {
                    json!({"type":"string","minLength":1,"description":"Use an addable name or alias from project_catalog. Subcircuit instances require one target circuit reference."})
                }
                "name" => json!({"type":"string","minLength":1}),
                _ => unreachable!(),
            };
        }
        let required: Vec<_> = std::iter::once("op")
            .chain(required.iter().copied())
            .collect();
        let mut variant = json!({"type":"object","required":required,"additionalProperties":false,"properties":fields});
        if let Some(prefix) = reference {
            variant["properties"]["id"] = id.clone();
            variant["properties"]["agent_id"] = persistent_id(prefix);
            variant["properties"]["alias"] = alias.clone();
            variant["oneOf"] = target.clone();
        }
        if matches!(
            op,
            "add_component"
                | "add_wire"
                | "connect_ports"
                | "connect_net"
                | "extract_subcircuit"
                | "layout_circuit"
                | "route_nets"
                | "auto_partition"
        ) {
            variant["properties"]["circuit"] = id.clone();
            variant["properties"]["circuit_alias"] = alias.clone();
            variant["oneOf"] = scope.clone();
        } else if matches!(op, "set_appearance" | "reset_appearance") {
            variant["properties"]["circuit"] = id.clone();
            variant["properties"]["circuit_alias"] = alias.clone();
            variant["oneOf"] =
                alternatives(&["id", "agent_id", "alias", "circuit", "circuit_alias"]);
            variant["description"] =
                "Change the definition's symbol while keeping existing parent wire coordinates."
                    .into();
        } else if matches!(reference, Some('c' | 'w')) {
            variant["properties"]["circuit_alias"] = alias.clone();
            variant["not"] = json!({"required":["circuit","circuit_alias"]});
        }
        if matches!(op, "connect_ports" | "connect_net") {
            variant["if"] = json!({"required":["tunnel_name"]});
            variant["then"] =
                json!({"required":["fallback"],"properties":{"fallback":{"const":"tunnel"}}});
        }
        if op == "layout_circuit" {
            variant["description"] = "Place components on the grid using logical nets or existing connectivity. Wire coordinates remain fixed unless cleared. Use route_nets to reconnect.".into();
        }
        if op == "auto_partition" {
            variant["description"]="Extract disjoint groups or automatically cluster internal logic, label each symbol and reconnect the parent.".into();
            variant["if"] = json!({"not":{"required":["groups"]}});
            variant["then"] = json!({"required":["policy"],"properties":{"policy":{"required":["subcircuits"],"properties":{"subcircuits":{"anyOf":[
                {"required":["auto_subcircuits"],"properties":{"auto_subcircuits":{"const":true}}},
                {"required":["max_components_per_sheet"],"properties":{"max_components_per_sheet":{"type":"integer"}}}
            ]}}}}});
        }
        if op == "extract_subcircuit" {
            variant["description"] = "Move distinct non-Pin components to a new definition, infer directional Pins and reconnect one instance. Use alias for the definition and instance_alias for the instance.".into();
        }
        if op == "add_component" {
            variant["if"] = json!({"properties":{"kind":{"pattern":"^[Ss][Uu][Bb][Cc][Ii][Rr][Cc][Uu][Ii][Tt]$"}}});
            let targets = alternatives(&["circuit_id", "circuit_agent_id", "circuit_target_alias"]);
            variant["then"] = json!({"oneOf":targets});
            variant["else"] = json!({"not":{"anyOf":targets}});
        }
        variants.push(variant);
    }
    let identity = json!({"type":"string","pattern":"^[A-Za-z0-9._-]{1,128}$"});
    let path = json!({"type":"string","maxLength":4096,"x-maxUtf8Bytes":4096});
    let source = json!({"type":"object","additionalProperties":false,"required":["plugin","version","path"],
        "properties":{"plugin":identity,"version":identity,"path":path,"fallback":path},
        "anyOf":[{"properties":{"path":{"minLength":1}}},{"required":["fallback"],"properties":{"fallback":{"minLength":1}}}]});
    let mut plugin_fields = crate::ProjectOp::plugin_document_schema();
    plugin_fields["properties"] = json!({"type":"object","additionalProperties":{"type":"string","maxLength":1024},
        "description":"String values keyed by property ID. Use plugin_catalog or the instance property_schema."});
    plugin_fields["circuit"] = id.clone();
    plugin_fields["alias"] = alias.clone();
    plugin_fields["circuit_alias"] = alias;
    let mut add = plugin_fields.clone();
    add["op"] = json!({"const":"add_plugin"});
    add["position"] = point;
    add["tool"] = identity.clone();
    add["plugin"] = identity.clone();
    add["version"] = identity;
    add["source"] = source;
    variants.push(json!({"type":"object","additionalProperties":false,"properties":add,
        "required":["op","position","tool"],"oneOf":scope,"anyOf":[{"required":["source"]},{"required":["plugin","version"]}]}));
    plugin_fields["op"] = json!({"const":"update_plugin"});
    plugin_fields["id"] = id;
    plugin_fields["agent_id"] = persistent_id('c');
    variants.push(json!({"type":"object","additionalProperties":false,"properties":plugin_fields,"required":["op"],"oneOf":target,"not":{"required":["circuit","circuit_alias"]}}));
    json!({"type":"array","items":{"oneOf":variants}})
}

fn describe_parameters(tool: &str, schema: &mut Value) {
    for (key, field) in schema["properties"].as_object_mut().unwrap() {
        if field.get("description").is_some() {
            continue;
        }
        let description = match key.as_str() {
            "action" => "Action ID declared by the plugin.",
            "agent_id" => "Persistent component ID.",
            "backup" => "Back up the previous file before replacing it.",
            "cases" => "Ordered tests with optional per-case setup and overrides.",
            "clear" => "Clear the entire RAM image.",
            "config" => "Portable preferences file.",
            "count" => "Number of memory words.",
            "dry_run" => "Preview without committing the batch.",
            "enabled" => "Enable automatic propagation.",
            "expected_output_sha256" => "Required revision when replacing an existing output.",
            "expected_sha256" => "Require this file revision before proceeding.",
            "fail_fast" => "Stop scheduling cases after failure.",
            "fill" => "Word to repeat over the requested range.",
            "id" => "Numeric component ID in the selected circuit.",
            "id_seed" => "Seed for reproducible document IDs.",
            "jobs" => "Maximum concurrent workers.",
            "label" if tool == "simulation_checkpoint" => "Optional checkpoint label.",
            "label" => "Exact component label.",
            "main" => "Name of the initial circuit.",
            "mode" => "Simulation execution mode.",
            "ops" => "Ordered edits to validate and commit atomically.",
            "output" => "Destination project path.",
            "path" if tool == "plugin_catalog" => "Wasm module path.",
            "path" => "Project file path.",
            "samples" => "Sample count for wide inputs.",
            "seed" => "Seed for reproducible sampling.",
            "session" => "Session ID returned by create, open or fork.",
            "setup" => "Initial input, plugin and RAM operations.",
            "steps" => "Ordered simulation operations and assertions.",
            "unknown" => "Drive a three-state input with X.",
            "value" => "Unsigned value within the input width.",
            "vcd" => "Waveform output and signals to record.",
            "watch" => "Signals to observe in request order.",
            "words" => "Consecutive binary or hexadecimal words.",
            _ => continue,
        };
        field["description"] = description.into();
    }
}

/// Shared operation catalog for MCP tools/list, CLI help and schema exports.
pub fn tool_list() -> Value {
    let string = json!({"type":"string","minLength":1});
    let mut tools = Vec::with_capacity(TOOLS.len());
    for (name, description, effect) in TOOLS {
        let (properties, required) = match name {
            "settings_catalog" | "project_catalog" => (json!({}), json!([])),
            "settings_get" => (json!({"config": string}), json!(["config"])),
            "settings_patch" => (
                json!({
                    "config": string, "dry_run": {"type": "boolean"},
                    "expected_sha256": {"type": "string", "pattern": "^[0-9a-fA-F]{64}$"},
                    "ops": {"type": "array", "items": {
                        "type": "object", "required": ["key", "value"], "additionalProperties": false,
                        "properties": {"key": string, "value": {}}
                    }}
                }),
                json!(["config", "dry_run", "ops"]),
            ),
            "project_patch" => (
                json!({"session":string,"dry_run":{"type":"boolean"},"expected_sha256":{"type":"string","pattern":"^[0-9a-fA-F]{64}$"},"ops":project_operations()}),
                json!(["session", "dry_run", "ops"]),
            ),
            "project_convert" => (
                json!({"session":string,"output":string,"expected_output_sha256":{"type":"string","pattern":"^[0-9a-fA-F]{64}$"},"backup":{"type":"boolean","default":true}}),
                json!(["session", "output"]),
            ),
            "project_save" => (
                json!({"session":string,"expected_sha256":{"type":"string","pattern":"^[0-9a-fA-F]{64}$"},"backup":{"type":"boolean","default":true}}),
                json!(["session"]),
            ),
            "simulation_open" => (
                json!({"session":string, "mode":{"type":"string", "enum":["auto","stable","event"], "default":"auto"}}),
                json!(["session"]),
            ),
            "simulation_plugin_action" => (
                json!({"session":string,
                    "id":{"type":["integer","null"],"minimum":1},
                    "agent_id":{"type":["string","null"],"pattern":"^c-[0-9a-f]{32}$"},
                    "action":{"type":"string","minLength":1},
                    "argument":simulation::plugin_argument()}),
                json!(["session", "action"]),
            ),
            "simulation_set_enabled" => (
                json!({"session":string, "enabled":{"type":"boolean"}}),
                json!(["session", "enabled"]),
            ),
            "project_create" => (
                json!({
                    "path":{"type":"string","pattern":"[.][Ll][Rr][Ss]$"},
                    "main":{"type":"string","minLength":1,"x-maxUtf8Bytes":1024,"default":"main"},
                    "id_seed":{"type":"string","minLength":1,"maxLength":128}
                }),
                json!(["path"]),
            ),
            "plugin_catalog" | "project_open" => (json!({"path": string}), json!(["path"])),
            _ => (json!({"session": string}), json!(["session"])),
        };
        let mut schema = json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false});
        if matches!(
            name,
            "simulation_open"
                | "project_netlist"
                | "project_metrics"
                | "project_check"
                | "simulation_test"
                | "simulation_batch"
        ) {
            schema["properties"]["circuit"] = json!({"oneOf":[{"type":"integer","minimum":1},{"type":"string","minLength":1}],"description":"Circuit ID, circuit agent_id or exact name."});
        }
        simulation::extend(name, &mut schema);
        describe_parameters(name, &mut schema);
        if name == "simulation_plugin_action" {
            schema["oneOf"] = json!([
                {"required":["id"],"properties":{"id":{"type":"integer"}}},
                {"required":["agent_id"],"properties":{"agent_id":{"type":"string"}}}
            ]);
        }
        tools.push(json!({"name":name, "description":description, "inputSchema":schema, "annotations":effect.annotations()}));
    }
    json!({"tools":tools})
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    New,
    Negotiated,
    Ready,
}

struct Failure(i32, Error);
impl Failure {
    fn invalid_params(message: impl ToString) -> Self {
        Self(-32602, Error::invalid(message))
    }
    fn response(self, id: Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":self.0,"message":self.1.message,"data":self.1}})
    }
}
enum Reply {
    Rpc(Value),
    Tool(crate::Result<Request>),
}

fn frame(value: &Value) -> Vec<u8> {
    let mut bytes = value.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

fn tool_frame(id: &Value, outcome: crate::Result<Value>) -> Vec<u8> {
    #[derive(serde::Serialize)]
    struct Text<'a> {
        r#type: &'static str,
        text: &'a str,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ToolResult<'a> {
        content: [Text<'a>; 1],
        is_error: bool,
        structured_content: &'a serde_json::value::RawValue,
    }
    #[derive(serde::Serialize)]
    struct Response<'a> {
        id: &'a Value,
        jsonrpc: &'static str,
        result: ToolResult<'a>,
    }

    let is_error = outcome.is_err();
    // Both MCP representations carry exactly the same serialized envelope.
    let structured = serde_json::value::to_raw_value(&envelope(outcome))
        .expect("JSON values serialize to memory");
    let response = Response {
        id,
        jsonrpc: "2.0",
        result: ToolResult {
            content: [Text {
                r#type: "text",
                text: structured.get(),
            }],
            is_error,
            structured_content: &structured,
        },
    };
    let mut bytes = serde_json::to_vec(&response).expect("JSON values serialize to memory");
    bytes.push(b'\n');
    bytes
}

enum Dispatch {
    Write(Vec<u8>),
    Pending,
    Notification,
}

struct Connection {
    phase: Phase,
}
impl Connection {
    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Reply, Failure> {
        if method == "ping" {
            return Ok(Reply::Rpc(json!({})));
        }
        if method == "initialize" {
            if self.phase != Phase::New {
                return Err(Failure(
                    -32600,
                    Error::new("already_initialized", "Connection already initialized."),
                ));
            }
            let requested = params["protocolVersion"]
                .as_str()
                .ok_or_else(|| Failure::invalid_params("Missing protocolVersion."))?;
            if !params["capabilities"].is_object()
                || !params["clientInfo"]["name"].is_string()
                || !params["clientInfo"]["version"].is_string()
            {
                return Err(Failure::invalid_params(
                    "Expected clientInfo and capabilities.",
                ));
            }
            self.phase = Phase::Negotiated;
            let version = if SUPPORTED.contains(&requested) {
                requested
            } else {
                REVISION
            };
            return Ok(Reply::Rpc(
                json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"logisim-agent","version":env!("CARGO_PKG_VERSION")}}),
            ));
        }
        if self.phase != Phase::Ready {
            return Err(Failure(
                -32002,
                Error::new(
                    "not_initialized",
                    "Complete the MCP initialization handshake first.",
                ),
            ));
        }
        match method {
            "tools/list" => Ok(Reply::Rpc(tool_list())),
            "tools/call" => {
                let name = params["name"]
                    .as_str()
                    .ok_or_else(|| Failure::invalid_params("Expected a tool name."))?;
                if !TOOLS.iter().any(|(n, ..)| *n == name) {
                    return Err(Failure(
                        -32602,
                        Error::new("unknown_tool", format!("Unknown tool: {name}")),
                    ));
                }
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !arguments.is_object() {
                    return Err(Failure::invalid_params("Expected a tool arguments object."));
                }
                Ok(Reply::Tool(Request::from_json(
                    json!({"tool":name,"arguments":arguments}),
                )))
            }
            _ => Err(Failure(
                -32601,
                Error::new("method_not_found", "Unknown JSON-RPC method."),
            )),
        }
    }
    fn receive(
        &mut self,
        message: Value,
        router: &mut Router,
        notify: impl Fn(router::Completion) + Send + 'static,
    ) -> Dispatch {
        let id = message.get("id");
        let method = message["method"].as_str();
        if message["jsonrpc"] != "2.0"
            || method.is_none()
            || id.is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64()))
        {
            return Dispatch::Write(frame(
                &Failure(
                    -32600,
                    Error::new("invalid_request", "Invalid JSON-RPC 2.0 request."),
                )
                .response(Value::Null),
            ));
        }
        let method = method.unwrap();
        let Some(id) = id else {
            if method == "notifications/initialized" && self.phase == Phase::Negotiated {
                self.phase = Phase::Ready;
            }
            return Dispatch::Notification;
        };
        let result = if message.get("params").is_some_and(|p| !p.is_object()) {
            Err(Failure::invalid_params(
                "Expected parameters as a JSON object.",
            ))
        } else {
            self.dispatch(method, &message["params"])
        };
        match result {
            Ok(Reply::Rpc(result)) => {
                Dispatch::Write(frame(&json!({"jsonrpc":"2.0","id":id,"result":result})))
            }
            Ok(Reply::Tool(request)) => router
                .submit(
                    id,
                    request,
                    message["params"]["arguments"]["session"].as_str(),
                    notify,
                )
                .map_or(Dispatch::Pending, Dispatch::Write),
            Err(error) => Dispatch::Write(frame(&error.response(id.clone()))),
        }
    }
}

fn input_error(e: Error) -> Vec<u8> {
    frame(
        &Failure(
            if e.code == "invalid_json" {
                -32700
            } else {
                -32600
            },
            e,
        )
        .response(Value::Null),
    )
}

enum Event {
    Line(crate::Result<Value>),
    Done(router::Completion),
    Eof(std::io::Result<()>),
}

pub fn run(
    service: Service,
    input: impl BufRead + Send + 'static,
    mut out: impl Write,
) -> std::io::Result<()> {
    use std::sync::mpsc;
    let mut connection = Connection { phase: Phase::New };
    let mut router = Router::new(service);
    let (events, inbox) = mpsc::channel();
    let (credits, reader) = io::reader(input, events.clone(), Event::Line, Event::Eof)?;
    let mut eof = None;
    let mut pending = 0;
    while eof.is_none() || pending != 0 {
        let frames = match inbox.recv().expect("connection event channel") {
            Event::Line(Ok(message)) => {
                let replies = events.clone();
                match connection.receive(message, &mut router, move |done| {
                    let _ = replies.send(Event::Done(done));
                }) {
                    Dispatch::Write(frame) => vec![frame],
                    Dispatch::Pending => {
                        pending += 1;
                        continue;
                    }
                    Dispatch::Notification => {
                        let _ = credits.send(());
                        continue;
                    }
                }
            }
            Event::Line(Err(error)) => vec![input_error(error)],
            Event::Done(done) => {
                let frames = router.finish(done);
                pending -= frames.len();
                frames
            }
            Event::Eof(result) => {
                eof = Some(result);
                continue;
            }
        };
        for frame in frames {
            out.write_all(&frame)?;
            out.flush()?;
            let _ = credits.send(());
        }
    }
    reader
        .join()
        .map_err(|_| std::io::Error::other("MCP input reader stopped"))?;
    eof.expect("input ended")
}
