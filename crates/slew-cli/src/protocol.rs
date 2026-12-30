//! The service boundary consumes the version before interpreting any tool fields.
//! Shell commands and Rust callers share the named argument decoder without framing.
use crate::{Error, PROTOCOL, Patch, ProjectOp, Request, Result, io, project::patch::indexed};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn consume_protocol(document: &mut Value) -> Result<()> {
    let fields = document
        .as_object_mut()
        .ok_or_else(|| Error::invalid("Expected a JSON object."))?;
    let received = fields.remove("protocol").unwrap_or(Value::Null);
    if received.as_u64() != Some(PROTOCOL.into()) {
        let mut error = Error::new(
            "unsupported_protocol",
            format!("Expected integer protocol {PROTOCOL}."),
        );
        error.details = json!({"expected":PROTOCOL,"received":received});
        return Err(error);
    }
    Ok(())
}

/// Validate the source document before shell flags can replace any field.
pub fn decode_suite(bytes: &[u8]) -> Result<(&'static str, Value)> {
    let mut spec = io::document(bytes)?;
    consume_protocol(&mut spec)?;
    let tool = if spec.get("cases").is_some() {
        "simulation_batch"
    } else {
        "simulation_test"
    };
    check_arguments(tool, &spec)?;
    Ok((tool, spec))
}

impl Request {
    pub fn from_json(mut document: Value) -> Result<Self> {
        consume_protocol(&mut document)?;
        let fields = document.as_object_mut().expect("protocol object");
        let arguments = fields
            .remove("arguments")
            .ok_or_else(|| invalid("arguments", "Missing arguments object."))?;
        let Some(Value::String(tool)) = fields.remove("tool") else {
            return Err(invalid("tool", "Expected a tool name."));
        };
        if let Some(key) = fields.keys().next() {
            return Err(invalid(key, "Unexpected request field."));
        }
        Self::from_arguments(&tool, arguments)
    }

    pub fn from_arguments(tool: &str, arguments: Value) -> Result<Self> {
        let decode = |error| match tool {
            "project_patch" | "project_plan" => crate::project::patch::decode_request(error),
            _ => error,
        };
        check_arguments(tool, &arguments).map_err(decode)?;
        // Externally tagged enum. Keep the original values for indexed diagnostics.
        let tagged = Value::Object([(tool.to_owned(), arguments)].into_iter().collect());
        Self::deserialize(&tagged)
            .map_err(|err| match tool {
                "project_patch" | "project_plan" => decode_error::<ProjectOp>(&tagged[tool], err),
                "settings_patch" => decode_error::<crate::Operation>(&tagged[tool], err),
                _ => Error::invalid(err),
            })
            .map_err(decode)
    }
}

impl<T: DeserializeOwned> Patch<T> {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let value = io::document(bytes)?;
        check_arguments("settings_patch", &value)?;
        Self::deserialize(&value).map_err(|e| decode_error::<T>(&value, e))
    }
}

fn invalid(path: &str, message: impl ToString) -> Error {
    let mut error = Error::invalid(message);
    error.details["field_path"] = path.into();
    error
}

fn decode_error<T: DeserializeOwned>(args: &Value, err: serde_json::Error) -> Error {
    for key in ["ops", "prefix_ops"] {
        if let Some(ops) = args[key].as_array() {
            for (i, op) in ops.iter().enumerate() {
                if let Err(error) = T::deserialize(op) {
                    return indexed(invalid(&format!("{key}[{i}]"), error), i);
                }
            }
        }
    }
    if let Some(op) = args.get("op")
        && let Err(error) = T::deserialize(op)
    {
        let i = args["prefix_ops"].as_array().map_or(0, Vec::len);
        return indexed(invalid("op", error), i);
    }
    Error::invalid(err)
}

fn named(value: &Value, path: &str) -> Result<()> {
    if !value.is_object() {
        return Err(invalid(path, "Expected a named JSON object."));
    }
    Ok(())
}

// A flattened operation otherwise reports only the enclosing operation on
// malformed drawing coordinates. Keep the original selector and slot index.
fn check_binding(item: &Value, path: &str) -> Result<()> {
    use crate::project::patch::connect::Target;
    let selector = &item["pin"];
    let error = |key: &str, message: String| {
        let mut e = invalid(&format!("{path}.{key}"), message);
        if selector.is_object() {
            e.details["selector"] = selector.clone();
        }
        e
    };
    named(selector, &format!("{path}.pin"))?;
    Target::deserialize(selector).map_err(|e| error("pin", e.to_string()))?;
    for (key, value) in item.as_object().expect("named binding") {
        match key.as_str() {
            "pin" => continue,
            "side" => slew_core::Facing::deserialize(value).map(|_| ()),
            "offset" => i32::deserialize(value).map(|_| ()),
            "position" => <[i32; 2]>::deserialize(value).map(|_| ()),
            _ => return Err(error(key, "Unknown binding field.".into())),
        }
        .map_err(|e| error(key, e.to_string()))?;
    }
    Ok(())
}

fn check_arguments(tool: &str, args: &Value) -> Result<()> {
    named(args, "arguments")?;
    if tool == "component_catalog" {
        if args.get("kind").is_some_and(|v| !v.is_string()) {
            return Err(invalid("kind", "Expected a built-in name or alias."));
        }
        if args.get("compact").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid("compact", "Expected a boolean."));
        }
    }
    if tool == "project_check"
        && let Some(scope) = args.get("scope")
        && !matches!(scope.as_str(), Some("definition" | "hierarchy"))
    {
        return Err(invalid("scope", "Use definition or hierarchy."));
    }
    if tool == "simulation_plugin_action"
        && args.get("id").is_some() == args.get("agent_id").is_some()
    {
        return Err(invalid(
            "arguments",
            "Supply exactly one of id and agent_id.",
        ));
    }
    for (key, value) in args.as_object().unwrap() {
        match key.as_str() {
            "ops" | "prefix_ops" => {
                let ops = value
                    .as_array()
                    .ok_or_else(|| invalid(key, "Expected an operation list."))?;
                for (i, op) in ops.iter().enumerate() {
                    let path = format!("{key}[{i}]");
                    named(op, &path)
                        .and_then(|()| check(tool, op, key, &path))
                        .map_err(|e| indexed(e, i))?;
                }
            }
            "metrics_options" if matches!(tool, "project_plan" | "project_patch") => {
                named(value, key)?;
                check(tool, value, key, key)?;
            }
            "op" if tool == "project_plan" => {
                let i = args["prefix_ops"].as_array().map_or(0, Vec::len);
                named(value, key)
                    .and_then(|()| check(tool, value, key, key))
                    .map_err(|e| indexed(e, i))?;
            }
            _ => check(tool, value, key, key)?,
        }
    }
    Ok(())
}

// Serde can accept positional sequences for structs, including inside untagged
// enums and flattened fields. Check the named parts before serde buffers them.
// Coordinates, polylines, matrices and columns retain their documented arrays.
fn check(tool: &str, value: &Value, field: &str, path: &str) -> Result<()> {
    if value.is_null() {
        return Err(invalid(
            path,
            "Omit unset fields instead of supplying null.",
        ));
    }
    let edit = matches!(tool, "project_patch" | "project_plan");
    let simulation = tool.starts_with("simulation_") || tool == "circuit_equivalence";
    if field == "guard"
        || (tool == "project_render" && matches!(field, "focus" | "overlays"))
        || (tool == "project_snapshot" && field == "neighborhood")
        || (edit
            && matches!(
                field,
                "policy"
                    | "routing"
                    | "subcircuits"
                    | "hard_limits"
                    | "source"
                    | "inside_guide"
                    | "outside_guide"
                    | "appearance"
                    | "eligibility"
                    | "approval"
                    | "pin"
                    | "of"
                    | "root"
                    | "endpoint"
                    | "target"
            ))
        || (simulation
            && (matches!(field, "observe" | "vcd" | "until" | "capture")
                || (field == "explain_on_failure" && !value.is_boolean())))
    {
        named(value, path)?;
    }
    if edit && matches!(field, "pin" | "of") {
        crate::project::patch::connect::Target::deserialize(value).map_err(|e| invalid(path, e))?;
    }
    if simulation && matches!(field, "target" | "ram") {
        crate::simulation::target::validate_selector(value, path)?;
        if tool == "simulation_trigger_reset_pulse" && value.get("port").is_some() {
            return Err(invalid(
                path,
                "A Reset Pulse target must identify a component without a port.",
            ));
        }
    }
    if !tool.is_empty()
        && matches!(field, "circuit" | "circuit_a" | "circuit_b")
        && !value.is_u64()
        && !value.is_string()
    {
        return Err(invalid(path, "Expected a circuit ID or name."));
    }
    match value {
        Value::Object(map) => {
            if edit
                && matches!(value["op"].as_str(), Some("route_nets" | "connect_nets"))
                && !map.contains_key("nets")
                && !map.contains_key("bundles")
            {
                return Err(invalid(&format!("{path}.nets"), "Supply nets or bundles."));
            }
            if edit && map.contains_key("op") {
                if matches!(
                    value["op"].as_str(),
                    Some("disconnect_net" | "reroute_nets" | "synthesize_circuit")
                ) && map.contains_key("circuit_agent_id")
                    && ["circuit", "circuit_alias", "owner_agent_id"]
                        .iter()
                        .any(|key| map.contains_key(*key))
                {
                    return Err(invalid(path, "Supply only one circuit selector."));
                }
                for choices in [
                    ["circuit", "circuit_alias", "owner_agent_id"],
                    ["circuit_id", "circuit_target_alias", "circuit_agent_id"],
                ] {
                    if choices.iter().filter(|&&key| map.contains_key(key)).count() > 1 {
                        return Err(invalid(
                            path,
                            format!("Supply only one of {}.", choices.join(", ")),
                        ));
                    }
                }
            }
            for (key, item) in map {
                if tool == "settings_patch"
                    && key == "value"
                    && value["key"] == "editor.default_font_size"
                {
                    continue;
                }
                let child = format!("{path}.{key}");
                if edit
                    && value["op"] == "synthesize_circuit"
                    && matches!(key.as_str(), "table" | "expressions")
                {
                    // Output names are opaque even when they spell protocol fields.
                    named(item, &child)?;
                    for (name, column) in item.as_object().unwrap() {
                        check("", column, "", &format!("{child}.{name}"))?;
                    }
                    continue;
                }
                if edit
                    && matches!(
                        value["op"].as_str(),
                        Some(
                            "connect_ports"
                                | "connect_net"
                                | "connect_nets"
                                | "route_nets"
                                | "reroute_nets"
                        )
                    )
                    && matches!(
                        key.as_str(),
                        "label_policy" | "quality" | "forbid_unrelated_label_hits"
                    )
                {
                    crate::policy::RoutingPolicy::deserialize(json!({key:item}))
                        .map_err(|e| invalid(&child, e))?;
                }
                if edit && key == "avoid_labels" {
                    crate::policy::LabelAvoidance::deserialize(item)
                        .map_err(|e| invalid(&child, e))?;
                }
                if edit && key == "keepouts" {
                    let boxes = item
                        .as_array()
                        .ok_or_else(|| invalid(&child, "Expected a list of rectangles."))?;
                    for (i, rect) in boxes.iter().enumerate() {
                        let at = format!("{child}[{i}]");
                        let bounds = crate::policy::KeepoutRect::deserialize(rect)
                            .map_err(|e| invalid(&at, e))?;
                        if !crate::policy::valid_keepout(&bounds) {
                            return Err(invalid(
                                &at,
                                "Use ordered rectangle corners within ±1000000.",
                            ));
                        }
                    }
                }
                if edit && field == "bundle" {
                    use crate::project::patch::connect::bundle::{BundleAxis, BundleMode};
                    match key.as_str() {
                        "axis" => BundleAxis::deserialize(item).map(|_| ()),
                        "mode" => BundleMode::deserialize(item).map(|_| ()),
                        "corner" => slew_core::routing::RouteCorner::deserialize(item).map(|_| ()),
                        "pitch" | "coordinate" => i32::deserialize(item).map(|_| ()),
                        "nets" if item.is_array() => Ok(()),
                        _ => {
                            return Err(invalid(
                                &child,
                                "Unexpected bundle field or invalid net list.",
                            ));
                        }
                    }
                    .map_err(|e| invalid(&child, e))?;
                }
                if edit && matches!(field, "align" | "distribute") {
                    use slew_core::layout::{AlignEdge, Axis, DistributeMode};
                    match key.as_str() {
                        "axis" => Axis::deserialize(item).map(|_| ()),
                        "mode" if field == "distribute" => {
                            DistributeMode::deserialize(item).map(|_| ())
                        }
                        "spacing" if field == "distribute" => i32::deserialize(item).map(|_| ()),
                        "edge" if field == "align" => AlignEdge::deserialize(item).map(|_| ()),
                        "members" if item.is_array() => Ok(()),
                        _ => {
                            return Err(invalid(
                                &child,
                                "Unexpected constraint field or invalid member list.",
                            ));
                        }
                    }
                    .map_err(|e| invalid(&child, e))?;
                }
                if edit && field == "appearance" {
                    match key.as_str() {
                        "kind" if item == "default" && map.len() == 1 => (),
                        "width" | "height"
                            if !item
                                .as_i64()
                                .is_some_and(|v| (20..=2000).contains(&v) && v % 10 == 0) =>
                        {
                            return Err(invalid(
                                &child,
                                "Use a multiple of 10 from 20 through 2000.",
                            ));
                        }
                        "width" | "height" | "title" | "fill" | "stroke" | "pin_labels"
                        | "replace_artwork" | "ports" | "require_all_pins" => (),
                        _ => {
                            return Err(invalid(
                                &child,
                                "Choose kind default alone, or supply package fields.",
                            ));
                        }
                    }
                }
                if edit && value["op"] == "update_appearance" && key == "preserve_artwork" {
                    return Err(invalid(
                        &child,
                        "Binding edits always preserve artwork. Omit preserve_artwork.",
                    ));
                }
                if edit
                    && (field == "appearance"
                        || matches!(
                            value["op"].as_str(),
                            Some("set_appearance" | "update_appearance")
                        ))
                {
                    match key.as_str() {
                        "replace_artwork"
                        | "materialize_default"
                        | "require_all_pins"
                        | "pin_labels" => bool::deserialize(item).map(|_| ()),
                        "width" | "height" => i32::deserialize(item).map(|_| ()),
                        "fill" | "stroke" => slew_core::Rgb::deserialize(item).map(|_| ()),
                        "title" => String::deserialize(item).map(|_| ()),
                        "ports" | "bindings" if !item.is_array() => {
                            return Err(invalid(&child, "Expected a list of Pin bindings."));
                        }
                        _ => Ok(()),
                    }
                    .map_err(|e| invalid(&child, e))?;
                }
                if edit
                    && (field == "routing"
                        || (field == "policy"
                            && !matches!(key.as_str(), "routing" | "subcircuits")))
                {
                    crate::policy::RoutingPolicy::deserialize(json!({key:item}))
                        .map_err(|e| invalid(&child, e))?;
                }
                if edit && field == "hard_limits" {
                    crate::policy::HardLimits::deserialize(json!({key:item}))
                        .map_err(|e| invalid(&child, e))?;
                }
                if edit
                    && (field == "net"
                        || matches!(
                            value["op"].as_str(),
                            Some(
                                "connect_ports"
                                    | "connect_net"
                                    | "connect_nets"
                                    | "route_nets"
                                    | "reroute_nets"
                                    | "auto_partition"
                                    | "extract_subcircuit"
                            )
                        ))
                {
                    use crate::project::patch::connect;
                    match key.as_str() {
                        "intent" | "tunnel_name" | "fallback" => {
                            return Err(invalid(&child, "Retired routing field."));
                        }
                        "order" => {
                            connect::Order::deserialize(item).map_err(|e| invalid(&child, e))?;
                        }
                        "tap_search" | "name_mode" | "allow_reverse" => {
                            connect::Controls::deserialize(json!({key:item}))
                                .map_err(|e| invalid(&child, e))?;
                        }
                        "style" => {
                            connect::Options::deserialize(json!({key:item}))
                                .map_err(|e| invalid(&child, e))?;
                        }
                        "corner" | "route_mode" => {
                            connect::GuideOptions::deserialize(json!({key:item}))
                                .map_err(|e| invalid(&child, e))?;
                        }
                        _ => {}
                    }
                }
                if edit && value["op"] == "layout_circuit" {
                    use slew_core::layout::{
                        ConnectivitySource, FanoutMode, TextPolicy, WireAction,
                    };
                    match key.as_str() {
                        "single_fanout" if !item.is_string() => {
                            named(item, &child)?;
                            FanoutMode::deserialize(&item["mode"])
                                .map_err(|e| invalid(&format!("{child}.mode"), e))?;
                        }
                        "single_fanout" => {
                            FanoutMode::deserialize(item).map_err(|e| invalid(&child, e))?;
                        }
                        "wire_action" => {
                            WireAction::deserialize(item).map_err(|e| invalid(&child, e))?;
                        }
                        "connectivity" => {
                            ConnectivitySource::deserialize(item)
                                .map_err(|e| invalid(&child, e))?;
                        }
                        "text" => {
                            TextPolicy::deserialize(item).map_err(|e| invalid(&child, e))?;
                        }
                        _ => {}
                    }
                }
                if edit
                    && key == "nets"
                    && (matches!(value["op"].as_str(), Some("route_nets" | "connect_nets"))
                        || field == "bundle")
                    && let Some(nets) = item.as_array()
                {
                    for (i, net) in nets.iter().enumerate() {
                        named(net, &format!("{child}[{i}]"))?;
                    }
                }
                if edit && value["op"] == "connect_ports" && matches!(key.as_str(), "from" | "to") {
                    named(item, &child)?;
                }
                if edit && field == "move" && key == "appearance" {
                    slew_core::SplitAppearance::deserialize(item)
                        .map_err(|e| invalid(&child, e))?;
                    continue;
                }
                // Map keys in these bags belong to users and plugins.
                if matches!(field, "properties" | "fixed_inputs" | "vectors" | "pin_map") {
                    if field == "properties" && key == "mapping" && item.is_array() {
                        continue; // null maps a Splitter bit to no branch
                    }
                    check("", item, "", &child)?;
                } else {
                    check(tool, item, key, &child)?;
                }
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                let child = format!("{path}[{i}]");
                if tool == "project_render" && field == "memory_views" {
                    named(item, &child)?;
                    named(&item["target"], &format!("{child}.target"))?;
                    if item["target"].get("alias").is_some() {
                        return Err(invalid(&child, "Use a component id or agent_id."));
                    }
                }
                if (tool == "project_snapshot" && field == "targets")
                    || (tool == "project_netlist" && field == "components")
                    || (tool == "project_render"
                        && matches!(field, "components" | "highlight_components"))
                {
                    named(item, &child)?;
                    crate::Reference::deserialize(item).map_err(|e| invalid(&child, e))?;
                    if item.get("alias").is_some() {
                        return Err(invalid(&child, "Use a component id or agent_id."));
                    }
                }
                if tool == "project_render"
                    && matches!(field, "endpoints" | "highlight_nets" | "highlight_boxes")
                {
                    named(item, &child)?;
                    if field != "highlight_boxes" {
                        if item.get("alias").is_some() || item.get("label").is_some() {
                            return Err(invalid(
                                &child,
                                "Use a component id or agent_id and a port.",
                            ));
                        }
                        crate::project::patch::connect::Endpoint::deserialize(item)
                            .map_err(|e| invalid(&child, e))?;
                    }
                }
                if edit
                    && matches!(
                        field,
                        "pinned"
                            | "lock_x"
                            | "lock_y"
                            | "partial_columns"
                            | "members"
                            | "keep_facing"
                            | "components"
                            | "moves"
                            | "net_overrides"
                            | "include"
                            | "exclude"
                            | "groups"
                            | "boundaries"
                            | "endpoints"
                            | "contacts"
                            | "taps"
                            | "ports"
                            | "bindings"
                            | "cells"
                    )
                    || simulation && matches!(field, "cases" | "setup" | "steps" | "all" | "any")
                {
                    named(item, &child)?;
                }
                if edit && matches!(field, "bundles" | "align" | "distribute") {
                    named(item, &child)?;
                    check(
                        tool,
                        item,
                        if field == "bundles" { "bundle" } else { field },
                        &child,
                    )?;
                    continue;
                }
                if edit && field == "partial_columns" && !item["index"].is_u64() {
                    return Err(invalid(
                        &format!("{child}.index"),
                        "Expected a nonnegative level index.",
                    ));
                }
                if edit && matches!(field, "ports" | "bindings") {
                    check_binding(item, &child)?;
                    continue;
                }
                if edit
                    && matches!(
                        field,
                        "pinned" | "keep_facing" | "members" | "lock_x" | "lock_y"
                    )
                {
                    crate::project::reference::Reference::deserialize(item)
                        .map_err(|e| invalid(&child, e))?;
                }
                if edit && field == "moves" {
                    if let Some(facing) = item.get("facing") {
                        slew_core::Facing::deserialize(facing)
                            .map_err(|e| invalid(&format!("{child}.facing"), e))?;
                    }
                    if let Some(target) = item.get("target") {
                        crate::project::reference::Reference::deserialize(target)
                            .map_err(|e| invalid(&format!("{child}.target"), e))?;
                    }
                    check(tool, item, "move", &child)?;
                } else if edit && field == "net_overrides" {
                    check(tool, item, "net", &child)?;
                } else if edit && field == "columns" {
                    check(tool, item, "members", &child)?;
                } else if edit && field == "nets" {
                    if item.is_array() {
                        check(tool, item, "endpoints", &child)?;
                    } else {
                        named(item, &child)?;
                        check(tool, item, "net", &child)?;
                    }
                } else {
                    // Capture validates aliased objects after extracting the alias.
                    if simulation
                        && matches!(field, "watch" | "signals")
                        && !(path.ends_with("capture.watch") && item.get("alias").is_some())
                    {
                        crate::simulation::target::validate_selector(item, &child)?;
                    }
                    if simulation && field == "path" && !item.is_string() && !item.is_u64() {
                        return Err(invalid(&child, "Expected a path segment ID or label."));
                    }
                    check(
                        tool,
                        item,
                        if field == "vectors" { field } else { "" },
                        &child,
                    )?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
