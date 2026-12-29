//! Document deltas are separate from insertion geometry and derived contacts.
use super::*;
use slew_core::Appearance;

const MAX_DELTAS: usize = 4096;
const MAX_BYTES: usize = 1024 * 1024;
#[derive(Default)]
pub(super) struct Fields {
    entries: Vec<Value>,
    total: usize,
    bytes: usize,
}

fn artwork(a: &Appearance) -> Value {
    let shapes = crate::project::appearance::shapes(a);
    json!({"anchor":a.anchor,"facing":a.facing,"ports":a.ports,"shapes":shapes})
}

fn properties(c: &Component) -> Value {
    let mut data = json!({"label":c.label,"font":c.font,"color":[c.color[0],c.color[1],c.color[2],c.color_alpha],
        "facing":c.facing,"bits":c.bits});
    crate::project::properties::describe(c, &mut data);
    if let Some(plugin) = &c.plugin {
        data["properties"] = json!(plugin.properties);
    }
    data
}

impl Fields {
    fn add(&mut self, entry: impl FnOnce() -> Value) {
        self.total += 1;
        if self.entries.len() >= MAX_DELTAS || self.bytes >= MAX_BYTES {
            return;
        }
        let delta = entry();
        let size = serde_json::to_vec(&delta).expect("document fields").len();
        if size + self.bytes <= MAX_BYTES {
            self.entries.push(delta);
            self.bytes += size;
        }
    }

    pub fn diff(mut self, old: &Project, new: &Project) -> Value {
        if old.plugin_sources != new.plugin_sources {
            self.add(||json!({"field":"plugin_sources","before":old.plugin_sources,"after":new.plugin_sources}));
        }
        let sheets: BTreeSet<_> = old
            .circuits
            .iter()
            .chain(&new.circuits)
            .map(|d| d.id)
            .collect();
        for circuit in sheets {
            if let (Some(before), Some(after)) = (old.circuit(circuit), new.circuit(circuit))
                && before.visibility != after.visibility
            {
                self.add(||json!({"field":"visibility","circuit":circuit,"before":before.visibility,"after":after.visibility}));
            }
            let a = old.circuit(circuit).map(|d| &d.circuit);
            let b = new.circuit(circuit).map(|d| &d.circuit);
            if a == b {
                continue;
            }
            let labels = (a.map(|s| &s.label), b.map(|s| &s.label));
            if labels.0 != labels.1 {
                self.add(||json!({"field":"label","circuit":circuit,"before":labels.0,"after":labels.1}));
            }
            let art = (
                a.and_then(|s| s.appearance.as_ref()),
                b.and_then(|s| s.appearance.as_ref()),
            );
            if art.0 != art.1 {
                for (pin, before, after) in
                    appearance::binding_changes(art.0.map(|a| &a.ports), art.1.map(|a| &a.ports))
                {
                    self.add(||json!({"field":"binding","circuit":circuit,"pin":pin,"before":before,"after":after}));
                }
                self.add(||json!({"field":"artwork","circuit":circuit,"before":art.0.map(artwork),"after":art.1.map(artwork)}));
            }
            let mut parts = BTreeMap::new();
            for p in a.into_iter().flat_map(|s| &s.components) {
                parts.insert(p.id, (Some(p), None));
            }
            for p in b.into_iter().flat_map(|s| &s.components) {
                parts.entry(p.id).or_default().1 = Some(p);
            }
            for (id, (before, after)) in parts {
                if before == after {
                    continue;
                }
                let (a, b) = (
                    before.map(properties).unwrap_or_default(),
                    after.map(properties).unwrap_or_default(),
                );
                let names: BTreeSet<_> = [&a, &b]
                    .into_iter()
                    .filter_map(Value::as_object)
                    .flat_map(|o| o.keys())
                    .collect();
                for name in names {
                    if a[name] == b[name] {
                        continue;
                    }
                    if matches!(name.as_str(), "input_plane" | "output_plane") {
                        for row in 0..32 {
                            for column in 0..32 {
                                let (x, y) = (&a[name][row][column], &b[name][row][column]);
                                if x != y {
                                    self.add(||json!({"field":"pla_cell","circuit":circuit,"id":id,
                                    "plane":if name=="input_plane" {"and"} else {"or"},"row":row,"column":column,"before":x,"after":y}));
                                }
                            }
                        }
                    } else {
                        self.add(||json!({"field":"property","circuit":circuit,"id":id,"name":name,"before":a[name],"after":b[name]}));
                    }
                }
                if before.or(after).unwrap().kind == Kind::Rom {
                    let mut cuts = BTreeSet::from([0]);
                    for c in [before, after].into_iter().flatten() {
                        cuts.extend(c.memory.contents.boundaries().map(|(at, _)| at));
                        cuts.insert(c.memory_capacity());
                    }
                    let mut start = 0;
                    for end in cuts.into_iter().skip(1) {
                        let word = |c: &Component| {
                            if start < c.memory_capacity() {
                                c.memory.contents.get(start)
                            } else {
                                0
                            }
                        };
                        let (x, y) = (before.map_or(0, word), after.map_or(0, word));
                        if x != y {
                            self.add(||json!({"field":"rom_range","circuit":circuit,"id":id,"start":start,"end":end,"before":x,"after":y}));
                        }
                        start = end;
                    }
                }
            }
        }
        json!({"fields":self.entries,"coverage":{"total":self.total,"returned":self.entries.len(),"complete":self.entries.len()==self.total,"max_entries":MAX_DELTAS,"max_bytes":MAX_BYTES}})
    }
}
