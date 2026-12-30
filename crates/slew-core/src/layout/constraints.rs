//! Keep selector provenance alongside resolved constraints until placement ends.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Rule {
    pub pinned: bool,
    pub x: Option<String>,
    pub y: Option<String>,
    pub column: Option<String>,
    pub facing: bool,
    pub keep: bool,
    pub header: bool,
    pub relative: bool,
    pub paths: Vec<String>,
}

impl Rule {
    pub fn path(&self, axis: &str) -> &str {
        if self.pinned {
            return &self.paths[0];
        }
        (if axis == "x" { &self.x } else { &self.y })
            .as_deref()
            .or(self.column.as_deref())
            .unwrap_or(if self.keep || self.header {
                "text"
            } else {
                "origin"
            })
    }
}

#[derive(Default)]
pub(super) struct Rules(pub BTreeMap<Id, Rule>);

impl Rules {
    pub fn error(
        &self,
        path: impl Into<String>,
        message: &'static str,
        ids: &[Id],
    ) -> Box<LayoutError> {
        let mut e = LayoutError::new(path, message);
        e.component_ids.extend_from_slice(ids);
        for id in ids {
            if let Some(rule) = self.0.get(id) {
                e.selector_paths.extend(rule.paths.iter().cloned());
            }
        }
        if !e.selector_paths.contains(&e.field_path) {
            e.selector_paths.push(e.field_path.clone());
        }
        e
    }

    fn add(&mut self, id: Id, field: &str, path: String) -> Result<()> {
        let Some(rule) = self.0.get(&id) else {
            return Err(self.error(path, "Unknown layout component.", &[id]));
        };
        if rule.pinned && field != "keep_facing" {
            return Err(self.error(
                path,
                "A pinned component cannot be locked or assigned again.",
                &[id],
            ));
        }
        let rule = self.0.get_mut(&id).unwrap();
        let duplicate = match field {
            "pinned" => std::mem::replace(&mut rule.pinned, true),
            "keep_facing" => std::mem::replace(&mut rule.facing, true),
            "lock_x" => rule.x.replace(path.clone()).is_some(),
            "lock_y" => rule.y.replace(path.clone()).is_some(),
            _ => rule.column.replace(path.clone()).is_some(),
        };
        if duplicate {
            return Err(self.error(path, "Repeated layout constraint.", &[id]));
        }
        rule.paths.push(path);
        Ok(())
    }

    pub fn columns(&self, config: &LayoutConfig, inferred: &[Vec<Id>]) -> Vec<Vec<Id>> {
        if let Some(cols) = &config.columns {
            return cols.clone();
        }
        let mut cols = vec![vec![]; inferred.len()];
        for col in config.partial_columns.iter().flatten() {
            if col.index >= cols.len() {
                cols.resize_with(col.index + 1, Vec::new)
            }
            cols[col.index].extend(&col.members);
        }
        for (level, ids) in inferred.iter().enumerate() {
            cols[level].extend(ids.iter().copied().filter(|id| {
                let r = &self.0[id];
                !r.pinned && r.column.is_none()
            }));
        }
        cols
    }
}

impl LayoutConfig {
    pub fn source(&self, wire_count: usize, has_nets: bool) -> Result<ConnectivitySource> {
        if wire_count != 0 && self.wire_action == WireAction::Reject {
            let mut e = LayoutError::new(
                "wire_action",
                "Layout rejected because the circuit already has wires.",
            );
            e.wire_count = Some(wire_count);
            return Err(e);
        }
        let source = self.connectivity.unwrap_or(if has_nets {
            ConnectivitySource::Explicit
        } else {
            ConnectivitySource::Physical
        });
        if has_nets != (source == ConnectivitySource::Explicit) {
            return Err(LayoutError::new(
                "nets",
                "Supply nets exactly when using explicit connectivity.",
            ));
        }
        Ok(source)
    }

    fn validate(&self) -> Result<()> {
        for (i, v) in [self.origin.x, self.origin.y].into_iter().enumerate() {
            if !(-COORD_LIMIT..=COORD_LIMIT).contains(&v) || v % GRID != 0 {
                let mut e = LayoutError::new(
                    format!("origin[{i}]"),
                    "Use a grid-aligned origin within coordinate limits.",
                );
                e.axes.push(["x", "y"][i]);
                return Err(e);
            }
        }
        for (field, n) in [("column_gap", self.column_gap), ("row_gap", self.row_gap)] {
            if !(20..=1000).contains(&n) || n % GRID != 0 {
                return Err(LayoutError::new(
                    field,
                    "Use grid gaps between 20 and 1000.",
                ));
            }
        }
        for (&id, &(a, b)) in self.visual_extents.iter().chain(
            self.rotated_extents
                .iter()
                .flat_map(|(id, extents)| extents.iter().map(move |(_, bounds)| (id, bounds))),
        ) {
            if a.x > b.x
                || a.y > b.y
                || [a.x, a.y, b.x, b.y]
                    .iter()
                    .any(|&v| !(-2 * COORD_LIMIT..=2 * COORD_LIMIT).contains(&v))
            {
                let mut error = LayoutError::new("visual_extents", "Invalid local visual bounds.");
                error.component_ids.push(id);
                return Err(error);
            }
        }
        for (i, &(a, b)) in self.keepouts.iter().enumerate() {
            if !supported(a) || !supported(b) || a.x > b.x || a.y > b.y {
                return Err(LayoutError::new(
                    format!("keepouts[{i}]"),
                    "Use ordered rectangles within coordinate limits.",
                ));
            }
        }
        for (i, d) in self.distribute.iter().enumerate() {
            if !(GRID..=1000).contains(&d.spacing) || d.spacing % GRID != 0 {
                return Err(LayoutError::new(
                    format!("distribute[{i}].spacing"),
                    "Use grid spacing between 10 and 1000.",
                ));
            }
        }
        let policy = &self.single_fanout;
        if !(GRID..=COORD_LIMIT).contains(&policy.distance) || policy.distance % GRID != 0 {
            return Err(LayoutError::new(
                "single_fanout.distance",
                "Use a positive grid distance within coordinate limits.",
            ));
        }
        if !(1..=MAX_OFFSETS).contains(&policy.offsets.len()) {
            return Err(LayoutError::new(
                "single_fanout.offsets",
                "Supply 1 to 64 perpendicular offsets.",
            ));
        }
        let mut seen = BTreeSet::new();
        for (i, &offset) in policy.offsets.iter().enumerate() {
            if !(-COORD_LIMIT..=COORD_LIMIT).contains(&offset)
                || offset % GRID != 0
                || !seen.insert(offset)
            {
                return Err(LayoutError::new(
                    format!("single_fanout.offsets[{i}]"),
                    "Use distinct grid offsets within coordinate limits.",
                ));
            }
        }
        if self.columns.is_some() && self.partial_columns.is_some() {
            return Err(LayoutError::new(
                "partial_columns",
                "Supply columns or partial_columns, never both.",
            ));
        }
        Ok(())
    }

    pub(super) fn constraints(&self, parts: &Parts) -> Result<Rules> {
        self.validate()?;
        let mut rules = Rules(parts.keys().map(|&id| (id, Rule::default())).collect());
        for (field, ids) in [
            ("pinned", &self.pinned),
            ("lock_x", &self.lock_x),
            ("lock_y", &self.lock_y),
            ("keep_facing", &self.keep_facing),
        ] {
            for (i, &id) in ids.iter().enumerate() {
                rules.add(id, field, format!("{field}[{i}]"))?;
            }
        }
        if let Some(columns) = &self.columns {
            for (i, ids) in columns.iter().enumerate() {
                if ids.is_empty() {
                    return Err(LayoutError::new(
                        format!("columns[{i}]"),
                        "Empty layout column.",
                    ));
                }
                for (j, &id) in ids.iter().enumerate() {
                    rules.add(id, "columns", format!("columns[{i}][{j}]"))?;
                }
            }
            let omitted: Vec<_> = rules
                .0
                .iter()
                .filter_map(|(&id, rule)| (!rule.pinned && rule.column.is_none()).then_some(id))
                .collect();
            if !omitted.is_empty() {
                return Err(rules.error(
                    "columns",
                    "Include every unpinned component in columns.",
                    &omitted,
                ));
            }
        }
        let mut seen = BTreeSet::new();
        for (i, col) in self.partial_columns.iter().flatten().enumerate() {
            if col.index > MAX_LEVEL || !seen.insert(col.index) {
                return Err(LayoutError::new(
                    format!("partial_columns[{i}].index"),
                    "Use distinct level indices from 0 to 4095.",
                ));
            }
            if col.members.is_empty() {
                return Err(LayoutError::new(
                    format!("partial_columns[{i}].members"),
                    "Empty partial column.",
                ));
            }
            for (j, &id) in col.members.iter().enumerate() {
                rules.add(
                    id,
                    "partial_columns",
                    format!("partial_columns[{i}].members[{j}]"),
                )?;
            }
        }
        for (key, members) in self
            .align
            .iter()
            .enumerate()
            .map(|(i, a)| (format!("align[{i}]"), &a.members))
            .chain(
                self.distribute
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (format!("distribute[{i}]"), &d.members)),
            )
        {
            if members.len() < 2 {
                return Err(rules.error(
                    format!("{key}.members"),
                    "Select at least two distinct components.",
                    members,
                ));
            }
            let mut seen = BTreeSet::new();
            for (i, &id) in members.iter().enumerate() {
                let path = format!("{key}.members[{i}]");
                if !seen.insert(id) || !parts.contains_key(&id) {
                    return Err(rules.error(
                        path,
                        "Select distinct components on this sheet.",
                        &[id],
                    ));
                }
                let r = rules.0.get_mut(&id).unwrap();
                r.relative = true;
                r.paths.push(path);
            }
        }
        for (&id, p) in parts {
            let r = rules.0.get_mut(&id).unwrap();
            if p.kind.is_annotation() && !r.pinned && r.column.is_none() {
                r.keep = self.text == TextPolicy::Keep;
                r.header = self.text == TextPolicy::Header;
            }
            let (a, b) = p.grid_bounds();
            for (axis, locked, anchor, min, max) in [
                ("x", r.x.is_some(), p.position.x, a.x, b.x),
                ("y", r.y.is_some(), p.position.y, a.y, b.y),
            ] {
                if ((r.pinned || locked) && anchor % GRID != 0)
                    || !(-COORD_LIMIT..=COORD_LIMIT).contains(&anchor)
                    || min < -COORD_LIMIT
                    || max > COORD_LIMIT
                {
                    let path = r.path(axis).to_owned();
                    let mut e = rules.error(
                        path,
                        "Invalid component bounds or off-grid locked anchor.",
                        &[id],
                    );
                    e.axes.push(axis);
                    e.bounds.push((a, b));
                    return Err(e);
                }
            }
        }
        Ok(rules)
    }
}
