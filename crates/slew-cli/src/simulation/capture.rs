//! Opt-in observations of committed ports. Resolve the scan once, retain raw
//! four-state words, and format evidence only when a caller requests it.
use super::{
    Bit, Port, Project, ProjectSimulator, Runtime, Scope, Signal, observe::Extent, resolve_watch,
};
use crate::{Error, Result, supplied};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slew_core::{Id, Kind};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

mod edges;

const MAX_CHANGES: usize = 4096;
const MAX_PORTS: usize = 4096;
const SCAN_WORK: usize = 16384;

// Only capture watches accept aliases. Strip them before passing the remaining
// selector through the same strict decoder as every other signal target.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(try_from = "Vec<Value>")]
struct Watches {
    targets: Vec<Value>,
    aliases: BTreeMap<usize, String>,
}

impl TryFrom<Vec<Value>> for Watches {
    type Error = String;

    fn try_from(mut targets: Vec<Value>) -> std::result::Result<Self, String> {
        let mut aliases = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for (index, target) in targets.iter_mut().enumerate() {
            if let Some(alias) = target.as_object_mut().and_then(|t| t.remove("alias")) {
                let name = alias.as_str().filter(|s| edges::token(s)).ok_or_else(|| {
                    format!("Use 1..32 letters, digits or _-.: for capture.watch[{index}].alias.")
                })?;
                if !seen.insert(name.to_owned()) {
                    return Err(format!("Duplicate capture alias {name}."));
                }
                aliases.insert(index, name.to_owned());
            }
        }
        Ok(Self { targets, aliases })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, deserialize_with = "supplied")]
    window: Option<usize>,
    #[serde(default)]
    watch: Watches,
    #[serde(default)]
    abnormal_changes: bool,
    #[serde(default, deserialize_with = "supplied")]
    path: Option<Vec<Value>>,
    #[serde(default)]
    scope: Extent,
    #[serde(default, deserialize_with = "supplied")]
    max_changes: Option<usize>,
    #[serde(default)]
    edge_summary: bool,
    #[serde(default, deserialize_with = "supplied")]
    max_edges: Option<usize>,
    #[serde(default)]
    include_table: bool,
}

impl Config {
    pub(super) fn validate(&self) -> Result<()> {
        if self.edge_summary {
            if self.watch.targets.is_empty() {
                return Err(Error::invalid(
                    "capture.edge_summary requires a nonempty capture.watch.",
                ));
            }
            if self.max_edges.is_some_and(|n| !(1..=4096).contains(&n)) {
                return Err(Error::invalid("Use capture.max_edges 1..4096."));
            }
        } else if !self.watch.aliases.is_empty() {
            return Err(Error::invalid(
                "Watch aliases require capture.edge_summary:true.",
            ));
        } else if self.max_edges.is_some() || self.include_table {
            return Err(Error::invalid(
                "max_edges and include_table:true require capture.edge_summary:true.",
            ));
        }
        if self.watch.targets.is_empty() && !self.abnormal_changes {
            return Err(Error::invalid(
                "Capture needs watch targets or abnormal_changes:true.",
            ));
        }
        if !(1..=256).contains(&self.window.unwrap_or(16))
            || !(1..=MAX_CHANGES).contains(&self.max_changes.unwrap_or(256))
        {
            return Err(Error::invalid(
                "Use capture.window 1..256 and max_changes 1..4096.",
            ));
        }
        super::target::validate_watch(&self.watch.targets)
    }
}

#[derive(Clone, Serialize)]
struct Terminal {
    path: Box<[Id]>,
    circuit: Id,
    component: Id,
    port: usize,
    #[serde(skip)]
    mismatch: bool,
}

impl Terminal {
    fn key(&self) -> (&[Id], Id, Id, usize) {
        (&self.path, self.circuit, self.component, self.port)
    }

    fn read(&self, sim: &ProjectSimulator) -> Signal {
        sim.view(&self.path)
            .and_then(|v| v.port_value(self.component, self.port))
            .expect("capture plan shares the runtime topology")
    }
}

// Limit even visits to empty instances, nets and components while preparing
// the scan. Keep a stable prefix: an omitted terminal must never look cleared.
struct Scan {
    remaining: usize,
    ports: Vec<Terminal>,
}

impl Scan {
    fn visit(
        &mut self,
        project: &Project,
        sim: &ProjectSimulator,
        path: &mut Vec<Id>,
        def: &slew_core::CircuitDefinition,
        subtree: bool,
    ) -> bool {
        let Some(view) = sim.view(path) else {
            return false;
        };
        for net in view.signal_nets() {
            if self.remaining == 0 {
                return false;
            }
            self.remaining -= 1;
            for &(component, port) in net.ports {
                if self.ports.len() == MAX_PORTS {
                    return false;
                }
                self.ports.push(Terminal {
                    path: path.as_slice().into(),
                    circuit: def.id,
                    component,
                    port,
                    mismatch: net.width_mismatch,
                });
            }
        }
        if subtree {
            for part in &def.circuit.components {
                if self.remaining == 0 {
                    return false;
                }
                self.remaining -= 1;
                if let Kind::Subcircuit(id) = part.kind {
                    let Some(child) = project.circuit(id) else {
                        return false;
                    };
                    if path.len() == super::target::MAX_DEPTH {
                        return false;
                    }
                    path.push(part.id);
                    if !self.visit(project, sim, path, child, true) {
                        return false;
                    }
                    path.pop();
                }
            }
        }
        true
    }
}

struct Plan {
    window: usize,
    max_changes: usize,
    watch: Box<[Terminal]>,
    scan: Box<[Terminal]>,
    incomplete: bool,
    bytes: usize,
}

impl Plan {
    fn compile(
        project: &Project,
        sim: &ProjectSimulator,
        config: Config,
        default: &[Value],
    ) -> Result<(Self, Option<edges::Options>)> {
        config.validate()?;
        let mut scope = Scope::resolve(project, sim, config.path.as_deref().unwrap_or(default))?;
        let ports = resolve_watch(project, sim, &scope, &config.watch.targets)?;
        let options = if config.edge_summary {
            Some(edges::Options {
                max_edges: config.max_edges.unwrap_or(512),
                include_table: config.include_table,
                names: edges::display_names(&ports, &config.watch.aliases)?,
            })
        } else {
            None
        };
        let watch: Box<[_]> = ports
            .into_iter()
            .map(|p| Terminal {
                path: p.scope.path.into(),
                circuit: p.scope.def.id,
                component: p.component.id,
                port: p.port,
                mismatch: false,
            })
            .collect();
        let mut scan = Scan {
            remaining: SCAN_WORK,
            ports: Vec::new(),
        };
        let incomplete = config.abnormal_changes
            && !scan.visit(
                project,
                sim,
                &mut scope.path,
                scope.def,
                matches!(config.scope, Extent::Subtree),
            );
        let scan = scan.ports.into_boxed_slice();
        // Charge immutable edge names once, outside the per-boundary loop.
        let bytes = size_of::<Self>()
            + options.as_ref().map_or(0, |o| {
                size_of_val(&*o.names) + o.names.iter().map(|s| s.len()).sum::<usize>()
            })
            + watch
                .iter()
                .chain(&scan)
                .map(|t| size_of::<Terminal>() + size_of_val(&*t.path))
                .sum::<usize>();
        Ok((
            Self {
                window: config.window.unwrap_or(16),
                max_changes: config.max_changes.unwrap_or(256),
                watch,
                scan,
                incomplete,
                bytes,
            },
            options,
        ))
    }
}

#[derive(Clone, Copy, Serialize)]
struct Stamp {
    generation: u64,
    tick: u64,
    relative_tick: Option<u64>,
    step: u64,
    pending: bool,
    settled: bool,
}

impl Stamp {
    fn key(self) -> (u64, u64, u64) {
        (self.generation, self.tick, self.step)
    }

    fn new(
        sim: &ProjectSimulator,
        generation: u64,
        step_origin: u64,
        relative_tick: Option<u64>,
    ) -> Self {
        let pending = !sim.is_settled();
        Self {
            generation,
            tick: sim.ticks(),
            relative_tick,
            step: sim.steps() - step_origin,
            pending,
            settled: !pending,
        }
    }
}

#[derive(Clone)]
struct Frame {
    stamp: Stamp,
    values: Box<[Signal]>,
    changes: Box<[Change]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Issues {
    x: u32,
    e: u32,
    mismatch: bool,
}

impl Issues {
    fn of(v: Signal, mismatch: bool) -> Self {
        let mut issues = Self {
            mismatch,
            ..Self::default()
        };
        if !mismatch {
            for bit in 0..v.width() {
                match v.bit(bit) {
                    Bit::Unknown => issues.x |= 1 << bit,
                    Bit::Error => issues.e |= 1 << bit,
                    _ => (),
                }
            }
        }
        issues
    }
    fn names(self) -> impl Iterator<Item = &'static str> {
        [
            (self.mismatch, "width_mismatch"),
            (self.e != 0, "e"),
            (self.x != 0, "x"),
        ]
        .into_iter()
        .filter_map(|(present, name)| present.then_some(name))
    }
}

#[derive(Clone)]
struct Change {
    index: usize,
    before: Option<Signal>,
    after: Signal,
}

impl Change {
    fn project(&self, terminal: &Terminal, stamp: Stamp, kind_field: &str) -> Value {
        let before = self
            .before
            .map(|v| Issues::of(v, terminal.mismatch))
            .unwrap_or_default();
        let after = Issues::of(self.after, terminal.mismatch);
        let kind = if before == Issues::default() {
            "entered"
        } else if after == Issues::default() {
            "cleared"
        } else {
            "changed"
        };
        let mut data = transition(terminal, stamp, self.before, self.after);
        data[kind_field] = kind.into();
        data["issue"] = json!(after.names().chain(before.names()).next());
        data["issues_before"] = before.names().map(Value::from).collect();
        data["issues_after"] = after.names().map(Value::from).collect();
        data
    }
}

fn transition(t: &Terminal, stamp: Stamp, before: Option<Signal>, after: Signal) -> Value {
    #[derive(Serialize)]
    struct Transition<'a> {
        #[serde(flatten)]
        terminal: &'a Terminal,
        #[serde(flatten)]
        stamp: Stamp,
        before: Option<String>,
        after: String,
    }
    json!(Transition {
        terminal: t,
        stamp,
        before: before.map(Signal::binary),
        after: after.binary()
    })
}

fn watched_transition(t: &Terminal, stamp: Stamp, before: Signal, after: Signal) -> Value {
    let mut entry = transition(t, stamp, Some(before), after);
    entry["change_kind"] = "changed".into();
    entry
}

#[derive(Clone)]
pub(super) struct Recorder {
    plan: Arc<Plan>,
    previous: Box<[Option<Signal>]>,
    // Preserve the before values of transitions at the oldest retained boundary.
    preceding: Box<[Signal]>,
    frames: VecDeque<Frame>,
    // MAX_CHANGES fits in u16. Keep the recorder's footprint unchanged
    // when no edge storage is requested.
    changes: u16,
    truncated: bool,
    edges: Option<Box<edges::Recorder>>,
}

impl Recorder {
    fn new(
        plan: Arc<Plan>,
        sim: &ProjectSimulator,
        stamp: Stamp,
        options: Option<edges::Options>,
    ) -> Self {
        let mut recorder = Self {
            previous: vec![None; plan.scan.len()].into_boxed_slice(),
            preceding: Box::default(),
            frames: VecDeque::new(),
            changes: 0,
            truncated: plan.incomplete,
            edges: None,
            plan,
        };
        recorder.push(sim, stamp);
        recorder.edges = options.map(|options| {
            Box::new(edges::Recorder::new(
                options,
                stamp,
                &recorder.frames[0].values,
            ))
        });
        recorder
    }

    pub(super) fn estimated_bytes(&self) -> usize {
        self.frame_bytes() + self.edges.as_ref().map_or(0, |e| e.estimated_bytes())
    }

    fn frame_bytes(&self) -> usize {
        size_of::<Self>()
            + self.plan.bytes
            + size_of_val(&*self.previous)
            + size_of_val(&*self.preceding)
            + self.frames.capacity() * size_of::<Frame>()
            + self.frames.len() * self.plan.watch.len() * size_of::<Signal>()
            + usize::from(self.changes) * size_of::<Change>()
    }

    fn push(&mut self, sim: &ProjectSimulator, stamp: Stamp) {
        let mut changes = Vec::new();
        for (index, t) in self.plan.scan.iter().enumerate() {
            // Width mismatches are fixed for the lifetime of the compiled plan.
            if t.mismatch && self.previous[index].is_some() {
                continue;
            }
            let after = t.read(sim);
            let before = self.previous[index].replace(after);
            if before == Some(after) {
                continue;
            }
            let old = before
                .map(|v| Issues::of(v, t.mismatch))
                .unwrap_or_default();
            if old != Issues::of(after, t.mismatch) {
                if changes.len() < self.plan.max_changes {
                    changes.push(Change {
                        index,
                        before,
                        after,
                    });
                } else {
                    self.truncated = true;
                }
            }
        }
        while self.frames.len() >= self.plan.window
            || usize::from(self.changes) + changes.len() > MAX_CHANGES
        {
            let removed = self.frames.pop_front().unwrap();
            self.preceding = removed.values;
            self.changes -= removed.changes.len() as u16;
            self.truncated = true;
        }
        self.changes += changes.len() as u16;
        self.frames.push_back(Frame {
            stamp,
            values: self.plan.watch.iter().map(|t| t.read(sim)).collect(),
            changes: changes.into_boxed_slice(),
        });
    }

    fn project(&self, project: &Project) -> Value {
        let boundaries: Vec<_> = self
            .frames
            .iter()
            .map(|f| {
                let mut data = json!(f.stamp);
                data["values"] = f.values.iter().map(|v| Value::from(v.binary())).collect();
                data
            })
            .collect();
        let changes: Vec<_> = self
            .frames
            .iter()
            .flat_map(|frame| {
                frame
                    .changes
                    .iter()
                    .map(|c| c.project(&self.plan.scan[c.index], frame.stamp, "kind"))
            })
            .collect();
        let mut summary = json!({"window":self.plan.window, "retained_boundaries":self.frames.len(),
            "truncated":self.truncated, "watch":self.plan.watch,
            "scanned_ports":self.plan.scan.len(), "max_changes":self.plan.max_changes});
        summary["boundaries"] = boundaries.into();
        summary["abnormal_changes"] = changes.into();
        if let Some(edges) = &self.edges {
            summary["edge_summary"] = json!(edges.summary(project, &self.plan.watch));
        }
        summary
    }
}

impl Runtime {
    pub(crate) fn configure_capture(
        &mut self,
        config: Option<Config>,
        run_path: Option<&[Value]>,
    ) -> Result<()> {
        let Some(config) = config else { return Ok(()) };
        let (plan, options) = Plan::compile(
            &self.template.project,
            &self.sim,
            config,
            run_path.unwrap_or_default(),
        )?;
        let recorder = Recorder::new(
            Arc::new(plan),
            &self.sim,
            self.stamp(run_path.map(|_| 0)),
            options,
        );
        let bytes = self.sim.estimated_bytes() + recorder.estimated_bytes();
        // A live run can still roll back to the previous configuration.
        self.lease.resize(if run_path.is_some() {
            bytes.max(self.lease.bytes())
        } else {
            bytes
        })?;
        self.capture = Some(Arc::new(recorder));
        Ok(())
    }

    fn stamp(&self, relative_tick: Option<u64>) -> Stamp {
        Stamp::new(&self.sim, self.generation, self.step_origin, relative_tick)
    }

    pub(super) fn reset_capture(&mut self) {
        if let Some(capture) = &self.capture {
            let recorder = Recorder::new(
                capture.plan.clone(),
                &self.sim,
                self.stamp(None),
                capture.edges.as_ref().map(|e| e.options.clone()),
            );
            self.capture = Some(Arc::new(recorder));
        }
    }

    pub(super) fn has_edge_summary(&self) -> bool {
        self.capture.as_ref().is_some_and(|r| r.edges.is_some())
    }

    pub(super) fn record(&mut self) {
        self.record_boundary::<true>(None);
    }

    /// Charge growth between ticks. A run picks its capture mode once,
    /// so the frame-only loop never inspects or accounts for edge storage.
    pub(super) fn record_boundary<const EDGES: bool>(
        &mut self,
        relative_tick: Option<u64>,
    ) -> usize {
        let Some(capture) = &mut self.capture else {
            return 0;
        };
        let stamp = Stamp::new(&self.sim, self.generation, self.step_origin, relative_tick);
        let recorder = Arc::make_mut(capture);
        recorder.push(&self.sim, stamp);
        let bytes = recorder.frame_bytes();
        if EDGES && let Some(edges) = &mut recorder.edges {
            edges.push(stamp, &recorder.frames.back().unwrap().values);
            return bytes + edges.estimated_bytes();
        }
        bytes
    }

    pub(super) fn attach_capture(&self, data: &mut Value) {
        if let Some(recorder) = &self.capture {
            data["capture"] = recorder.project(&self.template.project);
        }
    }

    pub(super) fn attach_fault_capture(&self, data: &mut Value) {
        if self.has_edge_summary() && data.get("capture").is_none() {
            self.attach_capture(data);
        }
    }

    pub(super) fn history(&self, target: &Port<'_>, nodes: &[slew_sim::explain::Node]) -> Value {
        let mut data = json!({"mode":"recent","evidence":"bounded_committed_history",
            "capture_enabled":self.capture.is_some(),"window":0,"retained_boundaries":0,
            "truncated":false,"target_transitions":[],"related_transitions":[]});
        let Some(recorder) = &self.capture else {
            return data;
        };
        let mut graph = BTreeMap::<_, Vec<usize>>::new();
        for (id, n) in nodes.iter().enumerate() {
            graph
                .entry((n.path.as_slice(), n.circuit, n.component, n.port))
                .or_default()
                .push(id);
        }
        let key = (
            target.scope.path.as_slice(),
            target.scope.def.id,
            target.component.id,
            target.port,
        );
        let mut direct = vec![];
        let mut related = vec![];
        let mut truncated = recorder.truncated
            || recorder
                .edges
                .as_ref()
                .is_some_and(|e| e.dropped_edges != 0);
        let mut add = |t: &Terminal, project: &dyn Fn() -> Value| {
            let Some(ids) = graph.get(&t.key()) else {
                return;
            };
            let destination = if t.key() == key {
                &mut direct
            } else {
                &mut related
            };
            if destination.len() == MAX_CHANGES {
                truncated = true;
                return;
            }
            let mut entry = project();
            entry["node_ids"] = json!(ids);
            destination.push(entry);
        };
        // Work newest first to keep recent evidence if projection reaches its cap.
        for (i, frame) in recorder.frames.iter().enumerate().rev() {
            let mut seen = BTreeSet::new();
            for change in frame.changes.iter().rev() {
                let t = &recorder.plan.scan[change.index];
                seen.insert(t.key());
                add(t, &|| change.project(t, frame.stamp, "change_kind"));
            }
            let previous = if i == 0 {
                &recorder.preceding
            } else {
                &recorder.frames[i - 1].values
            };
            for ((t, &before), &after) in recorder
                .plan
                .watch
                .iter()
                .zip(previous.iter())
                .zip(frame.values.iter())
                .rev()
            {
                if before != after && seen.insert(t.key()) {
                    add(t, &|| watched_transition(t, frame.stamp, before, after));
                }
            }
        }
        if let Some(edges) = &recorder.edges {
            // Frames are a contiguous suffix, including the before values
            // for the oldest stamp. Only earlier events can add evidence.
            let oldest = recorder.frames[0].stamp.key();
            for event in edges
                .events
                .iter()
                .rev()
                .skip_while(|e| e.stamp.key() >= oldest)
            {
                let mut seen = BTreeSet::new();
                for edge in event.changes.iter().rev() {
                    let t = &recorder.plan.watch[edge.signal];
                    if seen.insert(t.key()) {
                        add(t, &|| {
                            watched_transition(t, event.stamp, edge.before, edge.after)
                        });
                    }
                }
            }
        }
        direct.reverse();
        related.reverse();
        data["window"] = recorder.plan.window.into();
        data["retained_boundaries"] = recorder.frames.len().into();
        data["truncated"] = truncated.into();
        data["target_transitions"] = direct.into();
        data["related_transitions"] = related.into();
        data
    }
}
