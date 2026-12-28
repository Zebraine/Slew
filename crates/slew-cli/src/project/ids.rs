//! Only CLI sessions allocate persistent IDs. A preview reserves nothing in the live session.
use super::journal::{self, Journal};
use crate::{Error, Result};
use serde_json::Value;
use slew_core::{AgentIdKind, Circuit, Id, Project};
use std::collections::{BTreeMap, BTreeSet, HashSet, btree_map::Entry};
use std::sync::Arc;

/// Includes IDs of removed items until this session closes.
#[derive(Clone)]
pub(super) struct Issued(Arc<HashSet<u128>>);

impl Issued {
    pub(super) fn open(project: &mut Project) -> Result<Self> {
        let mut issued = Self(Arc::new(
            project
                .circuits
                .iter()
                .flat_map(|d| {
                    let ids = &d.circuit.agent_ids;
                    ids.circuit.into_iter().chain(ids.items.values().copied())
                })
                .collect(),
        ));
        let fresh = issued.fill_missing(project)?;
        issued.commit(fresh);
        Ok(issued)
    }

    pub(super) fn fill_missing(&self, project: &mut Project) -> Result<HashSet<u128>> {
        let mut fresh = HashSet::new();
        let mut next = || loop {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|e| Error::new("unavailable", e))?;
            let id = u128::from_be_bytes(bytes);
            if !self.0.contains(&id) && fresh.insert(id) {
                break Ok(id);
            }
        };
        for def in &mut project.circuits {
            let c = &mut def.circuit;
            let ids = &mut c.agent_ids;
            if ids.circuit.is_none() {
                ids.circuit = Some(next()?);
            }
            for item in c
                .components
                .iter()
                .map(|c| c.id)
                .chain(c.wires.iter().map(|w| w.id))
            {
                if let Entry::Vacant(slot) = ids.items.entry(item) {
                    slot.insert(next()?);
                }
            }
        }
        Ok(fresh)
    }

    pub(super) fn commit(&mut self, fresh: HashSet<u128>) {
        if !fresh.is_empty() {
            Arc::make_mut(&mut self.0).extend(fresh);
        }
    }
}

fn digest_id(bytes: &[u8]) -> u128 {
    let hash = crate::digest::sha256(bytes);
    u128::from_str_radix(&hash[..32], 16).expect("SHA-256 hex")
}

pub(super) fn initial(seed: &str, main: &str) -> u128 {
    digest_id(&serde_json::to_vec(&(seed, "init", main)).expect("serializable identity key"))
}

/// Frozen v1 identity input. JSON key order and omitted fields are significant.
/// Keep this allowlist independent of the public change and geometry projections.
/// User property dictionaries are opaque, including plugin keys named "facing".
#[derive(serde::Serialize)]
#[serde(transparent)]
struct SeedKey(BTreeMap<&'static str, Value>);

impl SeedKey {
    fn new(change: &Value, case: crate::SeedDirectionCase) -> Self {
        const FIELDS: &[&str] = &[
            "op",
            "id",
            "circuit",
            "alias",
            "circuit_alias",
            "owner_agent_id",
            "kind",
            "circuit_id",
            "circuit_agent_id",
            "circuit_target_alias",
            "position",
            "properties",
            "bounds",
            "label_bounds",
            "visual_bounds",
            "ports",
            "alignment",
            "from",
            "to",
            "name",
            "tool",
            "plugin",
            "version",
            "source",
            "font",
            "color",
            "label",
            "source_id",
            "bits",
            "output",
        ];
        let mut fields: BTreeMap<_, _> = FIELDS
            .iter()
            .filter_map(|&key| change.get(key).map(|v| (key, v.clone())))
            .collect();
        if change["op"] == "add_plugin"
            && let Some(v) = change.get("facing")
        {
            fields.insert("facing", v.clone());
        }
        for (key, allowed) in [
            (
                "ports",
                &["index", "name", "position", "bits", "role", "side"][..],
            ),
            (
                "alignment",
                &[
                    "field",
                    "axis",
                    "anchor",
                    "target",
                    "achieved",
                    "rounding_delta",
                ][..],
            ),
        ] {
            if let Some(Value::Array(rows)) = fields.get_mut(key) {
                for row in rows {
                    if let Some(row) = row.as_object_mut() {
                        row.retain(|k, _| allowed.contains(&k.as_str()));
                    }
                }
            }
        }
        if case == crate::SeedDirectionCase::Display
            && change["op"] == "add_component"
            && let Some(properties) = fields.get_mut("properties")
        {
            for field in ["facing", "label_facing"] {
                if let Some(value) = properties.get_mut(field)
                    && let Ok(facing) = super::edit::facing(field, value)
                {
                    *value = facing.name().into();
                }
            }
        }
        Self(fields)
    }
}

/// Derive provisional identities from the seed (defaulting to the session nonce) and edit.
/// A preview consumes no randomness or session state. Committed and retired IDs
/// remain reserved even when an object is removed later in the same transaction.
pub(super) struct BatchIds<'a> {
    pub(super) journal: Journal,
    seed: &'a str,
    issued: &'a Issued,
    direction_case: crate::SeedDirectionCase,
    pub(super) fresh: HashSet<u128>,
    pub(super) wires: BTreeMap<Id, BTreeMap<Id, BTreeSet<Id>>>,
    pub(super) stops: BTreeMap<Id, BTreeSet<slew_core::Point>>,
    pub(super) moved: BTreeMap<(Id, Id), (Id, Id)>,
}

impl<'a> BatchIds<'a> {
    pub(super) fn new(
        seed: &'a str,
        issued: &'a Issued,
        direction_case: crate::SeedDirectionCase,
    ) -> Self {
        Self {
            seed,
            issued,
            direction_case,
            journal: Journal::default(),
            fresh: HashSet::new(),
            wires: Default::default(),
            moved: Default::default(),
            stops: Default::default(),
        }
    }

    pub(super) fn allocate(&mut self, key: impl serde::Serialize) -> u128 {
        let mut bytes = serde_json::to_vec(&(self.seed, key)).expect("serializable identity key");
        loop {
            let id = digest_id(&bytes);
            if !self.issued.0.contains(&id) && self.fresh.insert(id) {
                return id;
            }
            bytes.push(0);
        }
    }

    pub(super) fn creation(&mut self, change: &Value) -> u128 {
        self.allocate(SeedKey::new(change, self.direction_case))
    }

    pub(super) fn add_item(
        &mut self,
        owner: Id,
        circuit: &mut Circuit,
        kind: AgentIdKind,
        id: Id,
        change: &mut Value,
    ) {
        change["id"] = id.into();
        let tag = circuit
            .agent_ids
            .items
            .entry(id)
            .or_insert_with(|| self.creation(change));
        change["agent_id"] = kind.encode(*tag).into();
        if kind == AgentIdKind::Wire {
            let w = *circuit.wires.iter().find(|w| w.id == id).unwrap();
            self.journal.wire(owner, w, *tag, "id");
        } else {
            let path = if change.get("op").is_some() {
                "id"
            } else if change.get("source_id").is_some() {
                "moved_components"
            } else if change.get("circuit_id").is_some() {
                "instance_id"
            } else if change.get("output").is_some() {
                "boundary_pins"
            } else {
                "tunnels"
            };
            self.journal.register(kind, owner, id, *tag, Some(path));
        }
    }

    /// Intermediate router and reroute segments are untagged until normalization.
    /// Give them transaction-only origins, without changing the document allocator.
    pub(super) fn sync_wires(&mut self, owner: Id, c: &Circuit) {
        for w in self.journal.changed_wires(owner, c) {
            let tag = self.allocate(("wire_origin", owner, w.id));
            self.journal.wire(owner, w, tag, "wires");
        }
    }

    pub(super) fn compose(&mut self, owner: Id, mapped: &BTreeMap<Id, BTreeSet<Id>>) -> Result<()> {
        let history = self.wires.entry(owner).or_default();
        let mut entries = 0;
        for survivors in history.values_mut() {
            *survivors = survivors
                .iter()
                .flat_map(|id| mapped.get(id).into_iter().flatten().copied())
                .collect();
            entries += survivors.len();
            journal::bound(entries, "wire_history")?;
        }
        for (&id, next) in mapped {
            if let std::collections::btree_map::Entry::Vacant(slot) = history.entry(id) {
                entries += next.len();
                journal::bound(entries, "wire_history")?;
                slot.insert(next.clone());
            }
        }
        Ok(())
    }

    /// Give pre-existing wire identities priority during a merge, even when the
    /// core retains a new segment's numeric ID. New split segments are tagged last.
    pub(super) fn normalize_wires(
        &mut self,
        owner: Id,
        circuit: &mut Circuit,
    ) -> Result<BTreeMap<Id, BTreeSet<Id>>> {
        self.sync_wires(owner, circuit);
        self.journal.admit()?;
        let mut provisional = BTreeMap::new();
        let items = &mut circuit.agent_ids.items;
        for wire in &circuit.wires {
            if let Entry::Occupied(entry) = items.entry(wire.id)
                && self.fresh.contains(entry.get())
            {
                provisional.insert(wire.id, entry.remove());
            }
        }
        let report = circuit
            .normalize_with_evidence(self.stops.entry(owner).or_default(), journal::LIMIT)
            .map_err(|context| journal::admission(context, "normalization"))?;
        let mapped = &report.mapped;
        self.compose(owner, mapped)?;
        for wire in &circuit.wires {
            circuit.agent_ids.items.entry(wire.id).or_insert_with(|| {
                provisional.get(&wire.id).copied().unwrap_or_else(|| {
                    self.allocate((
                        "wire_segment",
                        owner,
                        wire.id,
                        wire.a.x,
                        wire.a.y,
                        wire.b.x,
                        wire.b.y,
                    ))
                })
            });
        }
        self.journal.normalized(owner, circuit, &report)?;
        Ok(report.mapped)
    }
}
