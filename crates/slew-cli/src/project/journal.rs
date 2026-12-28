//! One disposable transaction. Numeric IDs are addresses, never identity.
//! An edge step describes a simultaneous mapping (including retained segments).
use super::reference::Aliases;
use crate::{Error, Result};
use serde::Serialize;
use serde_json::{Value, json};
use slew_core::{
    AgentIdKind as Kind, Circuit, Id, Point, Project, Wire, WireCut, WireNormalization,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) const LIMIT: usize = 262_144;
const MAX_EVIDENCE: usize = 64;
type Local = (Id, Id); // zero item slot denotes the owner itself
type Index = usize;

#[derive(Serialize)]
pub(super) struct Object {
    kind: &'static str,
    circuit: Id,
    owner_agent_id: String,
    id: Id,
    pub agent_id: String,
    local_ids: Vec<Id>,
    aliases: Vec<String>,
    present: bool,
    geometry_op_index: Option<usize>,
    #[serde(skip)]
    contributors: BTreeSet<usize>,
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
    Create,
    Read,
    Write,
    Remove,
    Constraint,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Effect {
    op_index: usize,
    object: Index,
    role: Role,
    field_path: String,
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    step: usize,
    from: Index,
    to: Option<Index>,
    kind: &'static str,
}

#[derive(Serialize)]
struct Cut {
    step: usize,
    wire: Index,
    position: [i32; 2],
    reason: &'static str,
    subject: Option<Index>,
    geometry_op_index: Option<usize>,
}

#[derive(Default)]
pub(super) struct Journal {
    pub op: usize,
    step: usize,
    objects: Vec<Object>,
    keys: HashMap<(Kind, u128, u128), Index>,
    local: BTreeMap<Local, Index>,
    owners: BTreeMap<Id, u128>,
    operations: BTreeSet<Effect>,
    lineage: BTreeSet<Edge>,
    cuts: Vec<Cut>,
    stops: BTreeMap<(Id, Point), usize>,
    wires: BTreeMap<Local, Wire>,
    provisional: BTreeMap<Local, u128>,
    parents: BTreeMap<Local, slew_core::Interface>,
    overflow: bool,
}

impl Journal {
    pub fn load(&mut self, project: &Project) -> Result<()> {
        for d in &project.circuits {
            let c = &d.circuit;
            self.register(
                Kind::Circuit,
                d.id,
                d.id,
                c.agent_ids.circuit.unwrap(),
                None,
            );
            for part in &c.components {
                self.register(
                    Kind::Component,
                    d.id,
                    part.id,
                    c.agent_ids.items[&part.id],
                    None,
                );
                if matches!(part.kind, slew_core::Kind::Subcircuit(_)) {
                    self.parents.insert((d.id, part.id), part.interface.clone());
                }
            }
            for w in &c.wires {
                self.register(Kind::Wire, d.id, w.id, c.agent_ids.items[&w.id], None);
                self.wires.insert((d.id, w.id), *w);
            }
        }
        self.admit()
    }

    fn full(&mut self) -> bool {
        self.overflow |=
            self.objects.len() + self.operations.len() + self.lineage.len() + self.cuts.len()
                >= LIMIT;
        self.overflow
    }

    pub fn admit(&self) -> Result<()> {
        if self.overflow {
            let mut e = Error::new("too_large", "Transaction identity journal limit exceeded.");
            e.details =
                json!({"phase":"admission","field_path":"identity","limit":LIMIT,"actual":LIMIT+1});
            return Err(request(e, "admission", "identity"));
        }
        Ok(())
    }

    pub fn register(
        &mut self,
        kind: Kind,
        owner: Id,
        id: Id,
        tag: u128,
        field: Option<&str>,
    ) -> Index {
        if kind == Kind::Circuit {
            self.owners.insert(owner, tag);
        }
        let key = (kind, self.owners[&owner], tag);
        let slot = (owner, if kind == Kind::Circuit { 0 } else { id });
        // A routed segment receives its first document tag only at normalization.
        // Keep its generation unless the tag is transferred from another input.
        if kind == Kind::Wire
            && let Some(origin) = self.provisional.remove(&slot)
            && !self.keys.contains_key(&key)
        {
            let index = self.keys.remove(&(kind, key.1, origin)).unwrap();
            self.keys.insert(key, index);
            self.objects[index].agent_id = kind.encode(tag);
        }
        if let Some(&index) = self.keys.get(&key) {
            self.local.insert(slot, index);
            let object = &mut self.objects[index];
            if object.id != id {
                object.local_ids.push(id);
                object.id = id;
            }
            object.present = true;
            return index;
        }
        let index = self.objects.len();
        self.keys.insert(key, index);
        self.local.insert(slot, index);
        self.objects.push(Object {
            kind: match kind {
                Kind::Circuit => "circuit",
                Kind::Component => "component",
                Kind::Wire => "wire",
            },
            circuit: owner,
            id,
            local_ids: vec![id],
            owner_agent_id: Kind::Circuit.encode(key.1),
            agent_id: kind.encode(tag),
            aliases: vec![],
            present: true,
            geometry_op_index: None,
            contributors: BTreeSet::new(),
        });
        if let Some(field) = field {
            self.effect(index, Role::Create, field, true);
            if kind != Kind::Circuit {
                self.record(owner, 0, Role::Write, "circuit", false);
            }
        }
        index
    }

    pub fn object(&self, owner: Id, id: Id) -> Option<&Object> {
        self.local.get(&(owner, id)).map(|&i| &self.objects[i])
    }

    fn effect(&mut self, index: Index, role: Role, path: &str, geometry: bool) {
        if self.full() {
            return;
        }
        if geometry {
            let o = &mut self.objects[index];
            o.geometry_op_index = Some(self.op);
            o.contributors = BTreeSet::from([self.op]);
        }
        self.operations.insert(Effect {
            op_index: self.op,
            object: index,
            role,
            field_path: path.to_owned(),
        });
    }

    pub fn record(&mut self, owner: Id, id: Id, role: Role, path: &str, geometry: bool) {
        if let Some(&index) = self.local.get(&(owner, id)) {
            self.effect(index, role, path, geometry);
        }
    }

    pub fn resolutions(&mut self, aliases: &mut Aliases) {
        let resolutions = aliases.take_resolutions();
        self.overflow |= resolutions.len() > LIMIT;
        for (owner, id, role, path) in resolutions {
            self.record(owner, id, role, &path, false);
        }
    }

    fn edge(&mut self, from: Index, to: Option<Index>, kind: &'static str) {
        if !self.full() {
            self.lineage.insert(Edge {
                step: self.step,
                from,
                to,
                kind,
            });
        }
    }

    pub fn retire(&mut self, owner: Id, id: Id, dest: Option<Local>, field: &str) {
        let Some(&index) = self.local.get(&(owner, id)) else {
            return;
        };
        if !self.objects[index].present {
            return;
        }
        self.step += 1;
        self.effect(index, Role::Remove, field, true);
        self.objects[index].present = false;
        self.wires.remove(&(owner, id));
        self.parents.remove(&(owner, id));
        let to = dest.map(|key| self.local[&key]);
        self.edge(index, to, if dest.is_some() { "move" } else { "remove" });
    }

    pub fn remove_owner(&mut self, owner: Id) {
        let ids: Vec<_> = self
            .local
            .range((owner, 0)..=(owner, Id::MAX))
            .map(|(&(o, id), _)| (o, id))
            .collect();
        for (o, id) in ids {
            self.retire(o, id, None, "circuit");
        }
    }

    pub fn stop(&mut self, owner: Id, at: Point) {
        self.stops.insert((owner, at), self.op);
    }

    pub fn wire(&mut self, owner: Id, w: Wire, tag: u128, field: &str) {
        let existing = self.wires.insert((owner, w.id), w).is_some();
        let index = self.register(Kind::Wire, owner, w.id, tag, Some(field));
        if field == "wires" {
            self.provisional.insert((owner, w.id), tag);
        } else if existing {
            // add_wire returns the existing ID for an identical segment.
            self.effect(index, Role::Read, field, false);
        }
    }

    pub fn branch(&mut self, owner: Id, part: Id, branch: slew_core::WireBranch) {
        self.step += 1;
        let from = self.local[&(owner, branch.source)];
        let to = self.local[&(owner, branch.segment.id)];
        self.edge(from, Some(from), "split");
        self.edge(from, Some(to), "split");
        if let Some(at) = branch.terminal
            && !self.full()
        {
            self.cuts.push(Cut {
                step: self.step,
                wire: from,
                position: super::point(at),
                reason: "terminal",
                subject: Some(self.local[&(owner, part)]),
                geometry_op_index: Some(self.op),
            });
        }
    }

    pub fn changed_wires(&mut self, owner: Id, c: &Circuit) -> Vec<Wire> {
        let mut added = vec![];
        let mut missing: BTreeSet<_> = self
            .wires
            .range((owner, 0)..=(owner, Id::MAX))
            .map(|(k, _)| k.1)
            .collect();
        for &w in &c.wires {
            missing.remove(&w.id);
            if let Some(old) = self.wires.get_mut(&(owner, w.id)) {
                if (old.a.min(old.b), old.a.max(old.b)) != (w.a.min(w.b), w.a.max(w.b)) {
                    *old = w;
                    self.record(owner, w.id, Role::Write, "wires", true);
                }
            } else {
                added.push(w);
            }
        }
        for id in missing {
            self.retire(owner, id, None, "wires");
        }
        added
    }

    pub fn changed_interfaces(&mut self, project: &Project) -> BTreeSet<Id> {
        let mut owners = BTreeSet::new();
        for d in &project.circuits {
            for p in &d.circuit.components {
                if matches!(p.kind, slew_core::Kind::Subcircuit(_)) {
                    let key = (d.id, p.id);
                    if let Some(old) = self.parents.get_mut(&key) {
                        if old != &p.interface {
                            let geometry = old.ports != p.interface.ports;
                            old.clone_from(&p.interface);
                            self.record(d.id, p.id, Role::Write, "interface", geometry);
                            self.record(d.id, 0, Role::Write, "circuit", false);
                            owners.insert(d.id);
                        }
                    } else {
                        self.parents.insert(key, p.interface.clone());
                    }
                }
            }
        }
        owners
    }

    pub fn normalized(&mut self, owner: Id, c: &Circuit, report: &WireNormalization) -> Result<()> {
        self.step += 1;
        let mut inputs = BTreeMap::<Id, Vec<Index>>::new();
        let mut causes = BTreeMap::<(Index, Point), BTreeSet<usize>>::new();
        for (&(wire, p), reasons) in &report.cuts {
            let index = self.local[&(owner, wire)];
            for cause in reasons {
                if self.full() {
                    return self.admit();
                }
                let (reason, subject) = match *cause {
                    WireCut::Terminal(id) => ("terminal", Some(self.local[&(owner, id)])),
                    WireCut::PerpendicularEndpoint(id) => {
                        ("perpendicular_endpoint", Some(self.local[&(owner, id)]))
                    }
                    WireCut::IntentionalStop => ("intentional_stop", None),
                };
                let writer = subject.map_or_else(
                    || self.stops.get(&(owner, p)).copied(),
                    |i| self.objects[i].geometry_op_index,
                );
                causes.entry((index, p)).or_default().extend(writer);
                self.cuts.push(Cut {
                    step: self.step,
                    wire: index,
                    position: super::point(p),
                    reason,
                    subject,
                    geometry_op_index: writer,
                });
            }
        }
        let mut previous = BTreeMap::new();
        for (&id, next) in &report.mapped {
            let index = self.local[&(owner, id)];
            previous.insert(
                index,
                (next.len(), self.objects[index].contributors.clone()),
            );
            self.objects[index].present = false;
            self.wires.remove(&(owner, id));
            for &dest in next {
                inputs.entry(dest).or_default().push(index);
            }
        }
        let mut contributor_count = 0;
        for &w in &c.wires {
            let sources = &inputs[&w.id];
            let tag = c.agent_ids.items[&w.id];
            let dest = self.register(Kind::Wire, owner, w.id, tag, None);
            self.wires.insert((owner, w.id), w);
            let mut contributors = BTreeSet::new();
            let mut cut_writers = BTreeSet::<usize>::new();
            for &src in sources {
                let (n, writers) = &previous[&src];
                contributors.extend(writers);
                // Only cuts bounding this survivor can have written its endpoints.
                // Avoid the quadratic product of every cut with every segment.
                for at in [w.a, w.b] {
                    cut_writers.extend(causes.get(&(src, at)).into_iter().flatten());
                }
                if *n > 1 {
                    self.edge(src, Some(dest), "split");
                }
                if sources.len() > 1 || (*n == 1 && src != dest) {
                    self.edge(src, Some(dest), "merge");
                }
            }
            contributors.extend(&cut_writers);
            contributor_count += contributors.len();
            bound(contributor_count, "wire_contributors")?;
            let op = self.op;
            if !previous.contains_key(&dest) && contributors.len() == 1 {
                self.op = *contributors.first().unwrap();
                self.effect(dest, Role::Create, "wires", false);
            }
            for writer in cut_writers {
                if previous.contains_key(&dest) && !previous[&dest].1.contains(&writer) {
                    self.op = writer;
                    self.effect(dest, Role::Write, "wires", false);
                }
            }
            self.op = op;
            self.objects[dest].geometry_op_index = contributors.last().copied();
            self.objects[dest].contributors = contributors;
        }
        self.admit()
    }

    pub fn project(&mut self, aliases: &Aliases) -> Value {
        for (name, owner, id) in aliases.identity_bindings() {
            if let Some(&index) = self.local.get(&(owner, id)) {
                self.objects[index].aliases.push(name.to_owned());
            }
        }
        for o in &mut self.objects {
            o.aliases.sort();
        }
        json!({"objects":self.objects,"operations":self.operations,"lineage":self.lineage,"cuts":self.cuts})
    }
}

pub(super) fn request(mut e: Error, phase: &str, path: &str) -> Error {
    if let (Some(used), Some(requested), Some(limit)) = (
        e.details["used_bytes"].as_u64(),
        e.details["requested_bytes"].as_u64(),
        e.details["limit_bytes"].as_u64(),
    ) {
        e.details["actual"] = used.saturating_add(requested).into();
        e.details["limit"] = limit.into();
    }
    let fields = e.details.as_object_mut().expect("error details");
    fields.entry("phase").or_insert(phase.into());
    fields.entry("field_path").or_insert(path.into());
    fields.entry("attribution").or_insert("request".into());
    fields.entry("op_indices").or_insert(json!([]));
    fields.entry("subjects").or_insert(json!([]));
    fields.entry("truncated").or_insert(false.into());
    e
}

pub(super) fn bound(count: usize, path: &'static str) -> Result<()> {
    if count <= LIMIT {
        return Ok(());
    }
    let mut context = slew_core::ValidationContext::default();
    context.limit(path, count, LIMIT);
    Err(admission(context, path))
}

pub(super) fn admission(context: slew_core::ValidationContext, path: &str) -> Error {
    let mut e = request(
        Error::new("too_large", "Transaction evidence limit exceeded."),
        "admission",
        path,
    );
    if let Some((actual, limit)) = context.budget {
        e.details["actual"] = actual.into();
        e.details["limit"] = limit.into();
    }
    e
}

impl Journal {
    pub fn hierarchy(
        &self,
        mut e: Error,
        project: &Project,
        root: Id,
        context: &slew_core::ValidationContext,
    ) -> Error {
        e.details["definition"] = root.into();
        e.details["circuit"] = context.circuit.into();
        if let Some((actual, limit)) = context.budget {
            e.details["actual"] = actual.into();
            e.details["limit"] = limit.into();
        }
        // Depth has one concrete path. Expansion counts span the reachable graph.
        let mut pending = vec![(root, 0)];
        let mut visited = BTreeSet::new();
        let mut subjects = BTreeSet::new();
        while let Some((owner, depth)) = pending.pop() {
            if !visited.insert(owner) {
                continue;
            }
            let Some(c) = project.circuit(owner) else {
                continue;
            };
            for part in &c.circuit.components {
                if context.path.get(depth).is_some_and(|&id| part.id != id) {
                    continue;
                }
                if let slew_core::Kind::Subcircuit(child) = part.kind {
                    subjects.insert(self.local[&(owner, part.id)]);
                    if context.path.is_empty() || depth + 1 < context.path.len() {
                        pending.push((child, depth + 1));
                    }
                }
            }
        }
        let mut ops = BTreeSet::new();
        for effect in &self.operations {
            let obj = &self.objects[effect.object];
            if effect.role != Role::Create || !obj.present {
                continue;
            }
            if subjects.contains(&effect.object)
                || (context.field == "hierarchy.items"
                    && visited.contains(&obj.circuit)
                    && obj.kind != "circuit")
            {
                subjects.insert(effect.object);
                ops.insert(effect.op_index);
            }
        }
        self.attribute(
            request(e, "hierarchy", context.field),
            subjects,
            ops,
            context.path.is_empty(),
        )
    }

    pub fn failure(
        &self,
        mut e: Error,
        phase: &str,
        context: &slew_core::ValidationContext,
    ) -> Error {
        let mut subjects = BTreeSet::new();
        let mut ops = BTreeSet::new();
        let aggregate =
            context.field != "items" && (context.budget.is_some() || context.circuit.is_none());
        if let Some((actual, limit)) = context.budget {
            e.details["actual"] = actual.into();
            e.details["limit"] = limit.into();
        }
        if let Some(owner) = context.circuit {
            e.details["circuit"] = owner.into();
        }
        for effect in &self.operations {
            let obj = &self.objects[effect.object];
            if context.circuit.is_some_and(|owner| owner != obj.circuit)
                || context
                    .item
                    .is_some_and(|id| id != obj.id || obj.kind == "circuit")
                || matches!(effect.role, Role::Read | Role::Constraint)
            {
                continue;
            }
            if context.field == "items" && (obj.kind == "circuit" || !obj.present) {
                continue;
            }
            if context.field == "items" && effect.role != Role::Create {
                continue;
            }
            if matches!(context.field, "name" | "label" | "appearance") {
                if obj.kind != "circuit"
                    || (effect.role != Role::Create && effect.field_path != context.field)
                {
                    continue;
                }
                ops.clear();
            }
            subjects.insert(effect.object);
            ops.insert(effect.op_index);
        }
        if context.field == "items" {
            for cut in &self.cuts {
                if self.objects[cut.wire].present
                    && cut.subject.is_none_or(|i| {
                        self.objects[i].present
                            && self.objects[i].geometry_op_index == cut.geometry_op_index
                    })
                    && context
                        .circuit
                        .is_none_or(|owner| self.objects[cut.wire].circuit == owner)
                {
                    ops.extend(cut.geometry_op_index);
                    subjects.insert(cut.wire);
                    subjects.extend(cut.subject);
                }
            }
        }
        self.attribute(request(e, phase, context.field), subjects, ops, aggregate)
    }

    pub fn constraint(&self, mut e: Error, op: usize, owner: Id, items: &BTreeSet<Id>) -> Error {
        e.details["constraint_op_index"] = op.into();
        let mut ops = BTreeSet::new();
        let mut subjects = BTreeSet::new();
        for &id in items {
            if let Some(&i) = self.local.get(&(owner, id)) {
                subjects.insert(i);
                ops.extend(&self.objects[i].contributors);
            }
        }
        if ops.is_empty() {
            ops.insert(op);
        }
        self.attribute(request(e, "normalize", "constraints"), subjects, ops, false)
    }

    pub fn collision(&self, e: Error, owner: Id, ids: [Id; 2]) -> Error {
        let subjects: BTreeSet<_> = ids.iter().map(|&id| self.local[&(owner, id)]).collect();
        let ops = subjects
            .iter()
            .filter_map(|&i| self.objects[i].geometry_op_index)
            .collect();
        self.attribute(
            request(e, "saveability", "appearance.ports"),
            subjects,
            ops,
            false,
        )
    }

    fn attribute(
        &self,
        mut e: Error,
        subjects: BTreeSet<Index>,
        ops: BTreeSet<usize>,
        aggregate: bool,
    ) -> Error {
        let attribution = if aggregate {
            "aggregate"
        } else {
            match ops.len() {
                0 => "request",
                1 => {
                    e.details["op_index"] = (*ops.first().unwrap()).into();
                    "exact"
                }
                _ => "joint",
            }
        };
        e.details["attribution"] = attribution.into();
        e.details["truncated"] = (e.details["truncated"] == true
            || ops.len() > MAX_EVIDENCE
            || subjects.len() > MAX_EVIDENCE)
            .into();
        e.details["op_indices"] = ops
            .into_iter()
            .take(MAX_EVIDENCE)
            .map(Value::from)
            .collect();
        e.details["subjects"] = subjects
            .into_iter()
            .take(MAX_EVIDENCE)
            .map(|i| json!(self.objects[i]))
            .collect();
        e
    }
}
