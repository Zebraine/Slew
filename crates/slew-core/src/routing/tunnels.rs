use super::*;

impl Layout<'_> {
    pub(super) fn reserve_captions(&mut self, frozen: usize) {
        let Some(geometry) = self.captions else {
            return;
        };
        for t in self
            .circuit
            .components
            .iter()
            .skip(frozen)
            .filter(|t| t.kind == Kind::Tunnel)
        {
            for item in geometry(t) {
                let rect = Rect::new(item.bounds.0, item.bounds.1);
                self.keepout_index.insert(self.keepouts.len(), rect);
                self.keepouts.push((rect, "label_keepout", Some(t.id)));
            }
        }
    }

    // Each proposed caption must clear frozen wires, prior stubs and reserved
    // corridors. Reuse the same test after optional tap paths have been added.
    fn caption_blocker(&self, t: &Component, plan: &Route, start: Point) -> Option<Blocker> {
        let geometry = self.captions?;
        for item in geometry(t) {
            let rect = Rect::new(item.bounds.0, item.bounds.1);
            if let Some(b) = self.obstruction(rect.min, rect.max) {
                return Some(b);
            }
            let frozen = self
                .circuit
                .wires
                .iter()
                .find(|w| rect.touches(Rect::new(w.a, w.b)));
            let local = plan
                .wires
                .iter()
                .any(|&(a, b)| rect.touches(Rect::new(a, b)));
            if frozen.is_some() || local || rect.touches(Rect::new(start, t.position)) {
                return Some(Blocker {
                    reason: "tunnel_caption",
                    component: None,
                    wire: frozen.map(|w| w.id),
                    foreign_net: None,
                    bounds: Some(item.bounds),
                    segment: (start, t.position),
                    point: rect.nearest(frozen.map_or(t.position, |w| w.a)),
                });
            }
        }
        None
    }

    pub(super) fn tunnels(
        &self,
        terminals: &[&Terminal<'_>],
        bits: u8,
        name: Option<&str>,
        allow_taps: bool,
    ) -> Result<Route, RouteError> {
        if bits == 0 {
            return Err(RouteError::Blocked);
        }
        let used: BTreeSet<_> = self
            .circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::Tunnel)
            .map(|c| c.label.as_str())
            .collect();
        let label = match name {
            Some(s) if used.contains(s) => return Err(RouteError::InvalidTunnelName),
            Some(s) => s.to_owned(),
            None => (1..)
                .map(|i| format!("net_{i}"))
                .find(|s| !used.contains(s.as_str()))
                .unwrap(),
        };
        let mut plan = Route::default();
        let mut failed = None;
        for t in terminals {
            // Prefer the requested terminal. An already wired group may have
            // another accessible terminal even if this one is boxed in.
            let mut blockers = Vec::new();
            let Some((start, tunnel)) = std::iter::once(*t)
                .chain(
                    self.nets
                        .terminals
                        .iter()
                        .filter(|p| p.net == t.net && p.point != t.point),
                )
                .find_map(|p| {
                    self.stub(p, &label, bits, &plan, &mut blockers)
                        .map(|c| (p.point, c))
                })
            else {
                let error = RouteError::StubFailed {
                    summary: Box::new(self.stub_summary(t, &plan, &label, bits)),
                    blockers,
                };
                if allow_taps {
                    failed = Some(error);
                    continue;
                }
                return Err(error);
            };
            plan.wires.push((start, tunnel.position));
            plan.tunnels.push(tunnel);
        }
        // In auto mode, a crowded terminal can still reach a nearby stub
        // by wire. Place the stubs first so their entire label footprints
        // become obstacles and all their anchors form one logical trunk.
        if plan.tunnels.len() != terminals.len() {
            if plan.tunnels.len() < 2 {
                return Err(failed.expect("at least one stub failed"));
            }
            let mut c = self.circuit.clone();
            let mut anchor = None;
            for t in &plan.tunnels {
                anchor = Some(c.add_component(t.clone()));
            }
            for &(a, b) in &plan.wires {
                c.add_wire(a, b);
            }
            let mut endpoints = vec![(anchor.expect("two or more stubs"), 0)];
            endpoints.extend(terminals.iter().map(|t| (t.component.id, t.index)));
            let nets = c.connectivity();
            let (remaining, _) = resolve(&nets, &endpoints, None, None, false)?;
            let mut layout = Layout::new(&c, &nets);
            layout.costs = self.costs;
            layout.keepout_index.clone_from(&self.keepout_index);
            layout.keepouts.clone_from(&self.keepouts);
            layout.captions = self.captions;
            layout.reserve_captions(self.circuit.components.len());
            layout.text.clone_from(&self.text);
            layout.objective = self.objective.map(|o| Objective { pair: None, ..o });
            layout.requested = remaining.iter().map(|t| t.net).collect();
            layout.attempts.get_mut().pass = self.attempts.borrow().pass;
            layout.attempts.get_mut().reversed = self.attempts.borrow().reversed;
            let tree = layout.tree(&remaining);
            self.attempts
                .borrow_mut()
                .append(layout.attempts.into_inner());
            plan.wires.extend(tree?.wires);
        }
        for (t, &(start, _)) in plan.tunnels.iter().zip(&plan.wires) {
            if let Some(b) = self.caption_blocker(t, &plan, start) {
                self.attempts.borrow_mut().reject(&b);
                return Err(RouteError::Blocked);
            }
        }
        Ok(plan)
    }

    fn stub(
        &self,
        terminal: &Terminal<'_>,
        label: &str,
        bits: u8,
        plan: &Route,
        blockers: &mut Vec<Blocker>,
    ) -> Option<Component> {
        let p = terminal.point;
        let mut directions = Facing::ALL;
        let side = terminal.component.port_side(terminal.index);
        directions.sort_by_key(|&dir| Some(dir) != side);
        let mut fallback = None;
        let mut best_cost = u64::MAX;
        for dir in directions {
            for length in 1..=4 {
                let tunnel = stub_component(p, dir, length, label, bits);
                let q = tunnel.position;
                let bounds = (length >= 2).then(|| Rect::body(&tunnel));
                if let Some(b) = self
                    .stub_blocker(terminal, plan, dir, q, bounds)
                    .or_else(|| bounds.and_then(|_| self.caption_blocker(&tunnel, plan, p)))
                {
                    let mut attempts = self.attempts.borrow_mut();
                    attempts.record("stub", b.segment, 0, Some(b.reason));
                    attempts.reject(&b);
                    attempts::sample(blockers, &b);
                    // A label may fit farther away. A blocked conductor cannot.
                    if bounds.is_none() || self.stub_blocker(terminal, plan, dir, q, None).is_some()
                    {
                        break;
                    }
                } else if length >= 2 {
                    if self.text.enabled() {
                        let path = [(p, q)];
                        let cost = metrics::length(p, q)
                            + self.boundary_cost(&path)
                            + self.text.assess(&path, |_| {});
                        if cost < best_cost {
                            best_cost = cost;
                            fallback = Some(tunnel);
                        }
                        // Extending an already legal stub cannot reduce its cost.
                        break;
                    }
                    if self.hugs_any_body(p, q) {
                        fallback.get_or_insert(tunnel);
                        break;
                    }
                    self.attempts.borrow_mut().record("stub", (p, q), 0, None);
                    return Some(tunnel);
                }
            }
        }
        if let Some(t) = &fallback {
            self.attempts
                .borrow_mut()
                .record("stub", (p, t.position), 0, None);
        }
        fallback
    }

    fn stub_summary(&self, t: &Terminal<'_>, plan: &Route, label: &str, bits: u8) -> StubSummary {
        let mut escape = None;
        let directions = Facing::ALL.map(|dir| {
            let mut first = None;
            // Probe four extra grid steps only for guidance. These are not route attempts.
            for length in 1..=8 {
                let tunnel = stub_component(t.point, dir, length, label, bits);
                let q = tunnel.position;
                if let Some(b) = self.stub_blocker(t, plan, dir, q, None) {
                    if length == 1 {
                        first = Some(b);
                    }
                    break;
                }
                if length > 4
                    && self
                        .stub_blocker(t, plan, dir, q, Some(Rect::body(&tunnel)))
                        .is_none()
                    && self.caption_blocker(&tunnel, plan, t.point).is_none()
                {
                    let offset = length * GRID;
                    if escape.is_none_or(|(_, best)| offset < best) {
                        escape = Some((dir, offset));
                    }
                    break;
                }
            }
            (dir, first)
        });
        StubSummary {
            component: t.component.id,
            port: t.index,
            point: t.point,
            directions,
            escape,
        }
    }

    // Call in increasing offset order. Test this step against bodies and
    // keepouts, and the full open stub and optional label against conductors.
    fn stub_blocker(
        &self,
        terminal: &Terminal<'_>,
        plan: &Route,
        dir: Facing,
        q: Point,
        bounds: Option<Rect>,
    ) -> Option<Blocker> {
        let p = terminal.point;
        let previous = q - dir.transform(Point::new(GRID, 0));
        let mut rejection = Blocker {
            reason: "body",
            point: q,
            segment: (p, q),
            component: None,
            wire: None,
            foreign_net: None,
            bounds: None,
        };
        if !routable(p) || !routable(q) {
            rejection.reason = "off_grid";
            return Some(rejection);
        }
        if let Some(b) = self.obstruction(previous, q) {
            return Some(Blocker {
                segment: (p, q),
                ..b
            });
        }
        if let Some(geometry) = self.captions {
            if let Some(rect) = bounds
                && let Some(b) = self.obstruction(rect.min, rect.max)
            {
                return Some(b);
            }
            for t in &plan.tunnels {
                for item in geometry(t) {
                    let rect = Rect::new(item.bounds.0, item.bounds.1);
                    if rect.touches(Rect::new(p, q)) || bounds.is_some_and(|r| r.touches(rect)) {
                        rejection.reason = "tunnel_caption";
                        rejection.bounds = Some(item.bounds);
                        rejection.point = rect.nearest(q);
                        return Some(rejection);
                    }
                }
            }
        }
        let stub = Rect::new(p + dir.transform(Point::new(1, 0)), q);
        let touches = |r: Rect| r.touches(stub) || bounds.is_some_and(|b| r.touches(b));
        if let Some(i) = self.blocking_bodies(previous, q).next().or_else(|| {
            bounds.and_then(|rect| {
                self.body_candidates(rect)
                    .find(|&i| self.bodies[i].1.touches(rect))
            })
        }) {
            let (id, body) = self.bodies[i];
            rejection.component = Some(id);
            rejection.point = body.nearest(q);
            rejection.bounds = Some((body.min, body.max));
        } else if let Some((&pin, &net)) = self.pins.iter().find(|(pin, _)| stub.contains(**pin)) {
            rejection.reason = "foreign_contact";
            rejection.point = pin;
            rejection.foreign_net = (net != terminal.net).then_some(net);
            rejection.component = self
                .nets
                .terminals
                .iter()
                .find(|t| t.point == pin)
                .map(|t| t.component.id);
        } else if let Some((i, w)) = self
            .circuit
            .wires
            .iter()
            .enumerate()
            .find(|(_, w)| touches(Rect::new(w.a, w.b)))
        {
            let net = self.nets.wire_nets[i];
            rejection.reason = "foreign_contact";
            rejection.wire = Some(w.id);
            rejection.foreign_net = (net != terminal.net).then_some(net);
            rejection.bounds = Some((w.a, w.b));
            rejection.point = Rect::new(w.a, w.b).nearest(q);
        } else if let Some(t) = plan.tunnels.iter().find(|t| touches(Rect::body(t))) {
            rejection.bounds = Some(t.grid_bounds());
            rejection.point = Rect::body(t).nearest(q);
        } else if let Some(&(a, b)) = plan.wires.iter().find(|&&(a, b)| touches(Rect::new(a, b))) {
            rejection.reason = "foreign_contact";
            rejection.bounds = Some((a, b));
            rejection.point = Rect::new(a, b).nearest(q);
        } else {
            return None;
        }
        Some(rejection)
    }
}

fn stub_component(p: Point, dir: Facing, length: i32, label: &str, bits: u8) -> Component {
    let mut tunnel = Component::new(
        Kind::Tunnel,
        p + dir.transform(Point::new(length * GRID, 0)),
    );
    tunnel.label = label.into();
    tunnel.bits = bits;
    tunnel.facing = dir.next().next();
    tunnel
}
