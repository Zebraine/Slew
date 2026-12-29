//! Build an editable definition and its expression evidence in one bounded pass.
use super::*;
use slew_core::CircuitDefinition;
use slew_core::generation::{
    Analysis, Cell, Form, GateBasis, GenerationOptions, MAX_EXPRESSION_BYTES, Minimizer,
    RebuildTarget, Sharing, SynthesisStyle, analysis_pins,
};

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Basis {
    #[default]
    Standard,
    Nand,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Cover {
    #[default]
    Sop,
    Pos,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(flatten)]
    scope: Scope,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    circuit_agent_id: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    alias: Option<String>,
    #[serde(default)]
    replace: bool,
    inputs: Vec<String>,
    outputs: Vec<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    table: Option<BTreeMap<String, Value>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    expressions: Option<BTreeMap<String, String>>,
    #[serde(default)]
    basis: Basis,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    style: Option<SynthesisStyle>,
    #[serde(default)]
    two_input_only: bool,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    form: Option<Cover>,
}

fn argument(path: &str, message: impl ToString) -> Error {
    let mut e = Error::invalid(message);
    e.details["field_path"] = path.into();
    e
}

fn limit(path: &str, message: impl ToString) -> Error {
    let mut e = Error::new("resource_limit", message);
    e.details["field_path"] = path.into();
    e
}

fn column(a: &mut Analysis, output: usize, path: &str, values: &Value) -> Result<()> {
    let rows = a.rows();
    let mut set = |row, value: &[u8]| {
        let cell = match value {
            b"0" => Cell::Zero,
            b"1" => Cell::One,
            b"x" | b"X" | b"-" => Cell::DontCare,
            _ => {
                return Err(argument(
                    &format!("{path}[{row}]"),
                    "Expected 0, 1, x, X or -.",
                ));
            }
        };
        a.set_cell(output, row, cell).map_err(|e| argument(path, e))
    };
    match values {
        Value::String(text) if text.len() == rows => {
            for (row, token) in text.bytes().enumerate() {
                set(row, &[token])?;
            }
        }
        Value::Array(items) if items.len() == rows => {
            for (row, item) in items.iter().enumerate() {
                set(
                    row,
                    match item.as_u64() {
                        Some(0) => b"0",
                        Some(1) => b"1",
                        _ => item.as_str().unwrap_or_default().as_bytes(),
                    },
                )?;
            }
        }
        _ => {
            return Err(argument(
                path,
                format!("Expected a string or array of {rows} cells."),
            ));
        }
    }
    Ok(())
}

impl Spec {
    fn generate(&self) -> Result<(Circuit, Analysis, Sharing)> {
        let (mut a, mode, columns) = match (&self.table, &self.expressions) {
            (Some(table), None) => (Analysis::default(), "table", table.len()),
            (None, Some(expressions)) if self.form.is_none() => {
                (Analysis::expressions(), "expressions", expressions.len())
            }
            (None, Some(_)) => return Err(argument("form", "Only truth tables accept form.")),
            _ => {
                return Err(argument(
                    "table",
                    "Supply exactly one of table or expressions.",
                ));
            }
        };
        if self.inputs.is_empty() || self.outputs.is_empty() {
            return Err(argument(
                if self.inputs.is_empty() {
                    "inputs"
                } else {
                    "outputs"
                },
                "Declare at least one input and one output.",
            ));
        }
        for (i, name) in self.inputs.iter().enumerate() {
            a.add_input(name.clone())
                .map_err(|e| argument(&format!("inputs[{i}]"), e))?;
        }
        for (i, name) in self.outputs.iter().enumerate() {
            a.add_output(name.clone())
                .map_err(|e| argument(&format!("outputs[{i}]"), e))?;
        }
        if columns != self.outputs.len() {
            return Err(argument(
                mode,
                "Supply exactly one entry for each declared output.",
            ));
        }
        for (i, name) in self.outputs.iter().enumerate() {
            let path = format!("{mode}.{name}");
            let missing = || argument(&path, "Missing declared output.");
            if let Some(table) = &self.table {
                column(&mut a, i, &path, table.get(name).ok_or_else(missing)?)?;
            } else if let Some(expressions) = &self.expressions {
                let text = expressions.get(name).ok_or_else(missing)?;
                if text.len() > MAX_EXPRESSION_BYTES {
                    return Err(limit(
                        &path,
                        format!("Expression exceeds {MAX_EXPRESSION_BYTES} bytes."),
                    ));
                }
                a.apply_expression(i, text)
                    .map_err(|e| argument(&path, e))?;
            }
        }
        let options = GenerationOptions {
            form: match self.form.unwrap_or_default() {
                Cover::Sop => Form::SumOfProducts,
                Cover::Pos => Form::ProductOfSums,
            },
            basis: match self.basis {
                Basis::Standard => GateBasis::Standard,
                Basis::Nand => GateBasis::Nand,
            },
            two_input_only: self.two_input_only,
            style: self.style.unwrap_or_default(),
        };
        // With complete, parsed columns the remaining failures are the shared
        // minimization budget and the generated item limit.
        Minimizer::default()
            .generate_with_stats(&a, options, || false)
            .map_err(|e| limit(mode, e))
    }

    fn target(&self, project: &Project, aliases: &Aliases) -> Result<Option<Id>> {
        let mut owner = self.scope.resolve(project, aliases)?;
        if let Some(tag) = &self.circuit_agent_id {
            if owner.is_some() {
                return Err(argument(
                    "circuit_agent_id",
                    "Supply only one circuit selector.",
                ));
            }
            owner = Some(reference::by_agent_id(project, AgentIdKind::Circuit, tag)?.1);
        }
        if self.name.is_some() == owner.is_some() {
            return Err(argument(
                "name",
                "Supply a new name or one existing circuit selector.",
            ));
        }
        if self.replace != owner.is_some() {
            return Err(argument(
                "replace",
                "Set replace to true for an existing circuit and omit it for a new one.",
            ));
        }
        if owner.is_some() && self.alias.is_some() {
            return Err(argument("alias", "Only new circuits accept an alias."));
        }
        if let Some(id) = owner
            && project.circuit(id).is_none()
        {
            return Err(invalid(format!("Unknown circuit {id}.")));
        }
        Ok(owner)
    }

    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        change: &mut Change,
    ) -> Result<()> {
        let target = self.target(project, aliases)?;
        let (generated, resolved, sharing) = self.generate()?;
        let owner = self.install(project, aliases, ids, target, generated)?;
        if change.planning {
            let mut op = change.value.take();
            if self.replace {
                let fields = op.as_object_mut().unwrap();
                for key in ["circuit_agent_id", "owner_agent_id", "circuit_alias"] {
                    fields.remove(key);
                }
                op["circuit"] = owner.into();
            }
            change.resolved = Some(op);
        }
        change.value = self.summary(project.circuit(owner).unwrap(), &resolved, sharing)?;
        Ok(())
    }

    fn install(
        &self,
        project: &mut Project,
        aliases: &mut Aliases,
        ids: &mut BatchIds,
        target: Option<Id>,
        mut generated: Circuit,
    ) -> Result<Id> {
        let owner = if let Some(owner) = target {
            let old = project.circuit(owner).unwrap();
            generated = RebuildTarget::bind_named(old)
                .rebuild(old, generated)
                .map_err(invalid)?;
            for part in &old.circuit.components {
                if generated.agent_ids.items.contains_key(&part.id) {
                    let changed = generated.component(part.id) != Some(part);
                    ids.journal.record(
                        owner,
                        part.id,
                        if changed { Role::Write } else { Role::Read },
                        "replace",
                        changed,
                    );
                } else {
                    ids.journal.retire(owner, part.id, None, "replace");
                }
            }
            for wire in &old.circuit.wires {
                ids.journal.retire(owner, wire.id, None, "replace");
            }
            ids.stops.remove(&owner);
            if old.circuit.appearance != generated.appearance {
                ids.journal
                    .record(owner, 0, Role::Write, "appearance", false);
            }
            owner
        } else {
            let owner = project.add(self.name.clone().unwrap()).map_err(invalid)?;
            aliases.bind(self.alias.as_deref(), AgentIdKind::Circuit, owner, owner)?;
            let tag = ids.allocate(("synthesize_circuit", owner, &self.name, &self.alias));
            generated.agent_ids.circuit = Some(tag);
            ids.journal
                .register(AgentIdKind::Circuit, owner, owner, tag, Some("name"));
            owner
        };
        for part in &generated.components {
            slew_file::validate_component(part, project).map_err(invalid)?;
            generated.agent_ids.items.entry(part.id).or_insert_with(|| {
                let tag = ids.allocate(("synthesize_component", owner, part.id));
                ids.journal.register(
                    AgentIdKind::Component,
                    owner,
                    part.id,
                    tag,
                    Some("components"),
                );
                tag
            });
        }
        for &wire in &generated.wires {
            let tag = ids.allocate(("synthesize_wire", owner, wire.id));
            generated.agent_ids.items.insert(wire.id, tag);
            ids.journal.wire(owner, wire, tag, "generated_wires");
        }
        *circuit(project, owner)? = generated;
        if self.replace {
            let ports = project.circuit(owner).unwrap().interface().ports;
            for parent in &project.circuits {
                for instance in &parent.circuit.components {
                    if instance.kind == Kind::Subcircuit(owner) && instance.interface.ports != ports
                    {
                        let mut e = field_error(
                            "replace",
                            "Replacement would change a parent instance's port bindings.",
                        );
                        e.details["circuit"] = parent.id.into();
                        e.details["component"] = instance.id.into();
                        return Err(e);
                    }
                }
            }
            // A reordered default package can become a custom appearance.
            // Its Pin IDs and offsets are unchanged, so parent wires stay put.
            project.refresh_interfaces(false);
        }
        Ok(owner)
    }

    fn summary(
        &self,
        def: &CircuitDefinition,
        resolved: &Analysis,
        sharing: Sharing,
    ) -> Result<Value> {
        let c = &def.circuit;
        let mut inputs = vec![];
        let mut outputs = vec![];
        for pin in analysis_pins(c) {
            let mut item = json!({"name":pin.label, "id":pin.id,
                "agent_id":AgentIdKind::Component.encode(c.agent_ids.items[&pin.id]),
                "position":crate::project::point(pin.position)});
            if pin.output {
                let expr = resolved
                    .supplied_expression(outputs.len())
                    .ok_or_else(|| invalid("Missing generated output expression."))?;
                item["expression"] = expr.text(&self.inputs).into();
                outputs.push(item);
            } else {
                inputs.push(item);
            }
        }
        let gates = c
            .components
            .iter()
            .filter(|p| matches!(p.kind, Kind::Gate(_)))
            .count();
        let mut summary = json!({
            "op":"synthesize_circuit","circuit":def.id,"name":def.name,"replaced":self.replace,
            "circuit_agent_id":AgentIdKind::Circuit.encode(c.agent_ids.circuit.unwrap()),
            "mode":if self.table.is_some() {"table"} else {"expressions"},
            "basis":self.basis,"two_input_only":self.two_input_only,
            "inputs":inputs,"outputs":outputs,
            "estimated_wires":c.wires.len(),"estimated_crossings":c.route_measurements().wire_crossings,
            "shared_terms":sharing.shared_terms,"shared_inverters":sharing.shared_inverters,
            "counts":{"components":c.components.len(),"pins":inputs.len()+outputs.len(),"gates":gates,"wires":c.wires.len()}
        });
        if let Some(style) = self.style {
            summary["style"] = json!(style);
        }
        if self.table.is_some() {
            summary["form"] = json!(self.form.unwrap_or_default());
        }
        if let Some(alias) = &self.alias {
            summary["alias"] = alias.clone().into();
        }
        Ok(summary)
    }
}
