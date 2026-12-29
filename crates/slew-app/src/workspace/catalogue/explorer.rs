use super::{LayoutTab, WorkspaceState, builtin, matches};
use crate::workspace::WorkspaceExt;
use slew_core::{CircuitDefinition, Id, Kind};
use slew_editor::{plugins, workspace::library::groups};

pub struct Explorer<'a> {
    pub builtins: Vec<(&'static str, Vec<Kind>)>,
    pub local: Vec<&'a CircuitDefinition>,
    pub snapshots: Vec<CircuitGroup<'a>>,
    pub libraries: Vec<CircuitGroup<'a>>,
    pub plugins: Vec<(usize, Vec<usize>)>,
}
pub struct CircuitGroup<'a> {
    pub key: String,
    pub name: &'a str,
    pub circuits: Vec<&'a CircuitDefinition>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LibraryBanner<'a> {
    pub library_name: &'a str,
    pub library_id: &'a str,
    pub source_available: bool,
    pub circuit_id: Id,
}

impl WorkspaceState {
    pub fn library_banner(&self) -> Option<LibraryBanner<'_>> {
        let circuit_id = self.active_circuit();
        let origin = self
            .project()
            .circuit(circuit_id)?
            .library_origin
            .as_ref()?;
        let source = self
            .project()
            .circuit_libraries
            .iter()
            .find(|s| s.id == origin.library_id)?;
        Some(LibraryBanner {
            library_id: &source.id,
            library_name: &source.name,
            circuit_id,
            source_available: self.host.available_libraries.contains(&source.id),
        })
    }

    pub fn explorer(&self, tab: LayoutTab, q: &str) -> Explorer<'_> {
        let mut view = Explorer {
            builtins: vec![],
            local: vec![],
            snapshots: vec![],
            libraries: vec![],
            plugins: vec![],
        };
        let project = self.project();
        let search = !q.is_empty();
        if tab == LayoutTab::Components || search {
            for g in groups() {
                let tools: Vec<_> = g
                    .tools
                    .iter()
                    .copied()
                    .filter(|k| builtin(*k, g.key, q))
                    .collect();
                if !tools.is_empty() {
                    view.builtins.push((g.key, tools))
                }
            }
            for (i, lib) in self.libraries.iter().enumerate() {
                let m = &lib.manifest;
                let tools: Vec<_> = m
                    .tools
                    .iter()
                    .enumerate()
                    .filter(|(_, tool)| {
                        [&tool.name, &tool.id, &m.name, &m.id]
                            .iter()
                            .any(|s| matches(s, q))
                            || matches(plugins::text(Some(&lib.presentation), &tool.name), q)
                            || matches(plugins::text(Some(&lib.presentation), &m.name), q)
                    })
                    .map(|(j, _)| j)
                    .collect();
                if !tools.is_empty() {
                    view.plugins.push((i, tools))
                }
            }
        }
        if tab == LayoutTab::Circuits || search {
            for c in &project.circuits {
                if !c.is_read_only()
                    && !self.groups.iter().any(|g| g.circuits.contains(&c.id))
                    && matches(&c.name, q)
                {
                    view.local.push(c);
                }
            }
            for g in &self.groups {
                let circuits: Vec<_> = g
                    .circuits
                    .iter()
                    .filter_map(|&id| project.circuit(id))
                    .filter(|c| !c.is_read_only() && (matches(&c.name, q) || matches(&g.name, q)))
                    .collect();
                if !circuits.is_empty() {
                    view.snapshots.push(CircuitGroup {
                        key: format!("lib/{}", g.circuits[0]),
                        name: &g.name,
                        circuits,
                    });
                }
            }
            for lib in &project.circuit_libraries {
                let all = matches(&lib.name, q) || matches(&lib.id, q);
                let circuits: Vec<_> = project
                    .circuits
                    .iter()
                    .filter(|c| {
                        c.library_origin
                            .as_ref()
                            .is_some_and(|o| o.library_id == lib.id && !o.transitive)
                            && (all || matches(&c.name, q))
                    })
                    .collect();
                if !circuits.is_empty() {
                    view.libraries.push(CircuitGroup {
                        key: format!("native/{}", lib.id),
                        name: &lib.name,
                        circuits,
                    });
                }
            }
        }
        view
    }
}
