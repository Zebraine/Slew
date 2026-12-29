//! Read-only projection shared by interactive sessions and isolated failing cases.
use super::{Bit, Port, Project, Runtime, Scope};
use crate::{Error, Result, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_sim::explain::{MAX_DEPTH, MAX_NODES};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(default)]
    history: History,
    #[serde(default)]
    path: Vec<Value>,
    #[serde(default, deserialize_with = "supplied")]
    bits: Option<Vec<u8>>,
    #[serde(default, deserialize_with = "supplied")]
    max_depth: Option<usize>,
    #[serde(default, deserialize_with = "supplied")]
    max_nodes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub(crate) target: Value,
    #[serde(flatten)]
    pub(crate) options: Options,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum OnFailure {
    Enabled(bool),
    Configured {
        #[serde(default, deserialize_with = "supplied")]
        target: Option<Value>,
        #[serde(default)]
        selection: Selection,
        #[serde(flatten)]
        options: Options,
    },
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
    #[default]
    Strict,
    FirstUnmatchedLeaf,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum History {
    #[default]
    None,
    Recent,
}

fn argument(field: &str, message: &str) -> Error {
    let mut e = Error::invalid(message);
    e.details["field_path"] = field.into();
    e
}

impl Options {
    fn validate(&self) -> Result<()> {
        if self.max_depth.is_some_and(|d| d > MAX_DEPTH) {
            return Err(argument("max_depth", "Use a depth from 0 to 32."));
        }
        if self
            .max_nodes
            .is_some_and(|n| !(1..=MAX_NODES).contains(&n))
        {
            return Err(argument("max_nodes", "Use a node budget from 1 to 512."));
        }
        if let Some(bits) = &self.bits {
            let mut mask = 0u32;
            if bits.is_empty()
                || bits.len() > 32
                || bits.iter().any(|&b| {
                    if b >= 32 || mask & (1 << b) != 0 {
                        return true;
                    }
                    mask |= 1 << b;
                    false
                })
            {
                return Err(argument(
                    "bits",
                    "Select 1 to 32 distinct LSB-based bit indices.",
                ));
            }
        }
        Ok(())
    }

    fn select<'a>(&self, project: &'a Project, rt: &Runtime, target: &Value) -> Result<Port<'a>> {
        self.validate()?;
        if !self.path.is_empty()
            && (target.get("path").is_some() || target.as_str().is_some_and(|t| t.contains('/')))
        {
            return Err(argument(
                "path",
                "Specify a path once, on the query or target.",
            ));
        }
        let scope = Scope::resolve(project, &rt.sim, &self.path)?;
        let port = Port::resolve(project, &rt.sim, &scope, target).map_err(|mut e| {
            e.details["field_path"] = "target".into();
            e.details["selector"] = target.clone();
            e
        })?;
        let width = port.read(&rt.sim).width();
        if width == 0 || self.bits.iter().flatten().any(|&b| b >= width) {
            let mut e = argument("bits", "Signal bit outside the resolved port width.");
            e.details["resolved_target"] = port.resolved();
            e.details["width"] = width.into();
            return Err(e);
        }
        Ok(port)
    }
}

fn bit(v: Bit) -> &'static str {
    match v {
        Bit::Zero => "0",
        Bit::One => "1",
        Bit::Unknown => "X",
        Bit::Error => "E",
    }
}

impl Query {
    pub(crate) fn execute(&self, rt: &Runtime, project: &Project) -> Result<Value> {
        let port = self.options.select(project, rt, &self.target)?;
        let sim = &rt.sim;
        let depth = self.options.max_depth.unwrap_or(12);
        let limit = self.options.max_nodes.unwrap_or(128);
        let bits = self
            .options
            .bits
            .clone()
            .unwrap_or_else(|| (0..port.read(sim).width()).collect());
        let graph = sim
            .explain(
                &port.scope.path,
                (port.component.id, port.port),
                &bits,
                depth,
                limit,
            )
            .map_err(Error::invalid)?;
        let nodes:Vec<_>=graph.nodes.iter().enumerate().map(|(id,n)|json!({
            "id":id,"path":n.path,"circuit":n.circuit,"component":n.component,"kind":n.kind,"port":n.port,
            "bit":n.bit,"net_id":n.net,"bit_id":n.alias,"role":n.role,"inlined":n.inlined,
            "resolved":bit(n.value),"drive":n.drive.map(bit),"pull":n.pull.map(bit),
            "finding":n.finding,"stop":n.stop.map(slew_sim::explain::Stop::name),"fault":n.fault
        })).collect();
        let edges: Vec<_> = graph
            .edges
            .into_iter()
            .map(|e| {
                json!({
                    "from":e.from,"to":e.to,"relation":e.relation,"cycle":e.cycle,"shared":e.shared,
                    "possible":e.relation=="possible_input"
                })
            })
            .collect();
        let mut data = json!({"resolved_target":port.resolved(),"bits":bits,"tick":sim.ticks(),"step":sim.steps()-rt.step_origin,
            "pending_count":sim.pending_count(),"pending":sim.pending_count()!=0,"settled":sim.is_settled(),
            "max_depth":depth,"max_nodes":limit,"roots":graph.roots,"nodes":nodes,"edges":edges,
            "truncated":!graph.truncated.is_empty(),"truncation":graph.truncated});
        if matches!(self.options.history, History::Recent) {
            data["history"] = rt.history(&port, &graph.nodes);
        }
        Ok(data)
    }
}

impl OnFailure {
    pub(super) fn validate(&self) -> Result<()> {
        if let Self::Configured { options, .. } = self {
            options.validate()?;
        }
        Ok(())
    }

    pub(super) fn capture(
        &self,
        rt: &Runtime,
        project: &Project,
        failure: &mut Value,
        watch: &[Value],
    ) {
        let (explicit, selection, mut options) = match self {
            Self::Enabled(false) => return,
            Self::Enabled(true) => (None, Selection::Strict, Options::default()),
            Self::Configured {
                target,
                selection,
                options,
            } => (target.as_ref(), *selection, options.clone()),
        };
        let target = if let Some(target) = explicit {
            target.clone()
        } else if failure.get("differing_bits").is_some() {
            if options.bits.is_none()
                && let Some(bits) = failure["differing_bits"]
                    .as_array()
                    .filter(|bits| !bits.is_empty())
            {
                options.bits = Some(
                    bits.iter()
                        .filter_map(|v| v.as_u64().map(|b| b as u8))
                        .collect(),
                );
            }
            failure["target"].clone()
        } else if let Some(leaves) = failure["deadline"]["leaves"].as_array() {
            let unmatched: Vec<_> = leaves
                .iter()
                .enumerate()
                .filter(|(_, leaf)| leaf["matched"] == false)
                .map(|(index, leaf)| json!({"index":index,"target":leaf["predicate"]["target"]}))
                .collect();
            match unmatched.as_slice() {
                [] => {
                    failure["explanation_stop"] = "no_signal_target".into();
                    return;
                }
                [first, rest @ ..]
                    if rest.is_empty() || matches!(selection, Selection::FirstUnmatchedLeaf) =>
                {
                    first["target"].clone()
                }
                _ => {
                    failure["explanation_stop"] = "ambiguous_deadline_leaves".into();
                    failure["explanation_candidates"] = unmatched.into();
                    return;
                }
            }
        } else if let [only] = watch {
            only.clone()
        } else {
            failure["explanation_stop"] = if watch.is_empty() {
                "no_signal_target"
            } else {
                "ambiguous_watch_targets"
            }
            .into();
            return;
        };
        // A selected failure already has its own root-relative identity.
        if explicit.is_none() && !options.path.is_empty() {
            failure["explanation_error"] = json!(argument(
                "path",
                "A separate path requires an explicit explanation target."
            ));
            return;
        }
        // Resolve only after capturing the primary failure, even for an explicit target.
        match (Query { target, options }).execute(rt, project) {
            Ok(graph) => failure["explanation"] = graph,
            Err(e) => failure["explanation_error"] = json!(e),
        }
    }
}
