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
#[serde(untagged)]
pub enum OnFailure {
    Enabled(bool),
    Selected(Query),
    Automatic(Options),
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
        let nodes:Vec<_>=graph.nodes.into_iter().enumerate().map(|(id,n)|json!({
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
        Ok(
            json!({"resolved_target":port.resolved(),"bits":bits,"tick":sim.ticks(),"step":sim.steps()-rt.step_origin,
            "pending_count":sim.pending_count(),"pending":sim.pending_count()!=0,"settled":sim.is_settled(),
            "max_depth":depth,"max_nodes":limit,"roots":graph.roots,"nodes":nodes,"edges":edges,
            "truncated":!graph.truncated.is_empty(),"truncation":graph.truncated}),
        )
    }
}

impl OnFailure {
    pub(super) fn validate(&self, project: &Project, rt: &Runtime) -> Result<()> {
        match self {
            Self::Selected(q) => {
                q.options.select(project, rt, &q.target)?;
            }
            Self::Automatic(options) => {
                options.validate()?;
                Scope::resolve(project, &rt.sim, &options.path)?;
            }
            _ => (),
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
        if matches!(self, Self::Enabled(false)) {
            return;
        }
        let automatic;
        let query = if let Self::Selected(query) = self {
            query
        } else {
            let target = failure
                .get("target")
                .filter(|_| failure.get("address").is_none())
                .or_else(|| {
                    failure["deadline"]["leaves"]
                        .as_array()?
                        .iter()
                        .find(|leaf| leaf["matched"] == false)?
                        .get("predicate")?
                        .get("target")
                })
                .or_else(|| {
                    if watch.len() == 1 {
                        watch.first()
                    } else {
                        None
                    }
                });
            let Some(target) = target else {
                failure["explanation_stop"] = "no_signal_target".into();
                return;
            };
            let mut options = if let Self::Automatic(options) = self {
                options.clone()
            } else {
                Options::default()
            };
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
            automatic = Query {
                target: target.clone(),
                options,
            };
            &automatic
        };
        // Keep the primary failure even when automatic selection has no usable signal.
        match query.execute(rt, project) {
            Ok(graph) => failure["explanation"] = graph,
            Err(e) => failure["explanation_error"] = json!(e),
        }
    }
}
