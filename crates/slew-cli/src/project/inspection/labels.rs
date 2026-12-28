//! Optional estimated text diagnostics. No font or runtime state is consulted.
use super::super::point;
use serde_json::{Value, json};
use slew_core::{Circuit, Component, LabelEstimate, Point};
use std::collections::BTreeMap;

pub(super) fn metrics(c: &Circuit, labels: bool, ranked: bool, all: bool, length: bool) -> Value {
    let metrics = c.ranked_metrics(all, length);
    let mut result = json!(metrics);
    if !labels && !ranked {
        return result;
    }
    let topology = c.connectivity();
    let nets: BTreeMap<_, _> = c
        .wires
        .iter()
        .zip(topology.wire_nets)
        .map(|(w, n)| (w.id, n))
        .collect();
    let layout = &mut result["layout"];
    let mut crossings = BTreeMap::<usize, Vec<usize>>::new();
    for (index, crossing) in metrics.layout.crossing_points.iter().enumerate() {
        layout["crossing_points"][index]["wire_ids"] = json!(crossing.wires);
        layout["crossing_points"][index]["legs"] = crossing
            .wires
            .into_iter()
            .map(|wire_id| {
                let net_id = nets[&wire_id];
                crossings.entry(net_id).or_default().push(index);
                json!({"net_id":net_id,"wire_id":wire_id})
            })
            .collect();
    }
    if labels {
        let mut items: Vec<_> = c
            .components
            .iter()
            .flat_map(|component| {
                component
                    .estimated_labels()
                    .into_iter()
                    .map(move |label| (component, label))
            })
            .collect();
        items.sort_by_key(|(c, l)| (l.bounds.0.x, c.id));
        let mut overlaps = vec![];
        let mut collisions = vec![];
        for (i, (component, label)) in items.iter().enumerate() {
            let (a, b) = label.bounds;
            for (other, rhs) in &items[i + 1..] {
                let (x, y) = rhs.bounds;
                if x.x >= b.x {
                    break;
                }
                if let Some(bounds) = intersection(a, b, x, y, false) {
                    overlaps.push(json!({"a":owner(component,label),"b":owner(other,rhs),"bounds":bounds,"source":"core_estimate","space":"world"}));
                }
            }
            for wire in &c.wires {
                let min = Point::new(wire.a.x.min(wire.b.x), wire.a.y.min(wire.b.y));
                let max = Point::new(wire.a.x.max(wire.b.x), wire.a.y.max(wire.b.y));
                if let Some([from, to]) = intersection(a, b, min, max, true) {
                    collisions.push(json!({"wire_id":wire.id,"net_id":nets[&wire.id],"owner":owner(component,label),
                        "from":from,"to":to,"source":"core_estimate","space":"world"}));
                }
            }
        }
        layout["labels"] = json!({"source":"core_estimate","space":"world","excluded":["interface_artwork","interface_text","runtime_values","pin_markings","pla_dimensions"]});
        layout["labels"]["items"] = items
            .into_iter()
            .map(|(c, label)| owner(c, &label))
            .collect();
        layout["label_overlaps"] = overlaps.into();
        layout["wire_label_collisions"] = collisions.into();
    }
    if all {
        let mut ranked = result["top_longest_nets"].take();
        for (item, net) in ranked
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(&metrics.top_longest_nets)
        {
            item["crossing_indices"] = json!(crossings.remove(&net.id).unwrap_or_default());
        }
        result["top_longest_nets"] = Value::Array(
            ranked
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| n["span"] != 0 || n["fanout"].as_u64().unwrap() >= 2)
                .take(10)
                .cloned()
                .collect(),
        );
        result["nets"] = ranked;
    }
    result
}

fn owner(c: &Component, label: &LabelEstimate) -> Value {
    json!({"id":c.id,"kind":c.kind.name(),"label":label.text,"object_kind":label.kind,
        "bounds":[point(label.bounds.0),point(label.bounds.1)]})
}
fn intersection(a: Point, b: Point, x: Point, y: Point, segment: bool) -> Option<[[i32; 2]; 2]> {
    let min = [a.x.max(x.x), a.y.max(x.y)];
    let max = [b.x.min(y.x), b.y.min(y.y)];
    let valid = if segment {
        min[0] <= max[0] && min[1] <= max[1] && min != max
    } else {
        min[0] < max[0] && min[1] < max[1]
    };
    valid.then_some([min, max])
}
