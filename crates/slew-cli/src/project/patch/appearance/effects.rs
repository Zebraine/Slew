//! Per-edit effects use the same bindings and contact witnesses as the normalized diff.
use crate::project::{
    journal::{Journal, Role},
    point,
};
use serde_json::{Value, json};
use slew_core::{Id, Kind, Point, Project};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::project::patch) struct Effects {
    owner: Id,
    bindings: BTreeMap<Id, Point>,
    parents: BTreeMap<(Id, Id), Value>,
}

impl Effects {
    pub(in crate::project::patch) fn record(journal: &mut Journal, owner: Id, value: &Value) {
        for (i, binding) in value["binding_changes"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            journal.record(
                owner,
                binding["pin"].as_u64().unwrap(),
                Role::Write,
                &format!("binding_changes[{i}]"),
                false,
            );
            journal.record(owner, 0, Role::Write, "appearance", false);
        }
        for (i, contact) in value["parent_contacts"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            journal.record(
                contact["circuit"].as_u64().unwrap(),
                contact["component"].as_u64().unwrap(),
                Role::Write,
                &format!("parent_contacts[{i}]"),
                false,
            );
        }
    }

    // A Pin edit changes the component list first. Until refresh, both the
    // document bindings and every cached instance interface still describe the input.
    pub(in crate::project::patch) fn capture(project: &Project, owner: Id) -> Self {
        let bindings = project
            .circuit(owner)
            .unwrap()
            .circuit
            .appearance
            .as_ref()
            .map(|a| a.ports.clone())
            .unwrap_or_default();
        Self {
            owner,
            bindings,
            parents: contacts(project, owner),
        }
    }

    pub(in crate::project::patch) fn report(self, project: &Project, change: &mut Value) {
        let mut bindings = Vec::new();
        for (pin, before, after) in binding_changes(
            Some(&self.bindings),
            project
                .circuit(self.owner)
                .unwrap()
                .circuit
                .appearance
                .as_ref()
                .map(|a| &a.ports),
        ) {
            bindings.push(json!({"pin":pin,"before":before,"after":after}));
        }
        change["binding_changes"] = bindings.into();
        change["parent_contacts"] = contacts(project, self.owner)
            .into_iter()
            .filter_map(|(key, after)| {
                let before = self.parents.get(&key)?;
                (before != &after).then(
                    || json!({"circuit":key.0,"component":key.1,"before":before,"after":after}),
                )
            })
            .collect();
    }
}

pub(in crate::project::patch) fn binding_changes<'a>(
    before: Option<&'a BTreeMap<Id, Point>>,
    after: Option<&'a BTreeMap<Id, Point>>,
) -> impl Iterator<Item = (Id, Option<[i32; 2]>, Option<[i32; 2]>)> + 'a {
    let pins: BTreeSet<_> = before
        .into_iter()
        .chain(after)
        .flat_map(|map| map.keys().copied())
        .collect();
    pins.into_iter().filter_map(move |pin| {
        let old = before.and_then(|map| map.get(&pin)).copied().map(point);
        let new = after.and_then(|map| map.get(&pin)).copied().map(point);
        (old != new).then_some((pin, old, new))
    })
}

fn contacts(project: &Project, id: Id) -> BTreeMap<(Id, Id), Value> {
    project
        .circuits
        .iter()
        .flat_map(|def| {
            def.circuit
                .components
                .iter()
                .filter(move |c| c.kind == Kind::Subcircuit(id))
                .map(|c| ((def.id, c.id), super::super::diff::contacts(def, c)))
        })
        .collect()
}
