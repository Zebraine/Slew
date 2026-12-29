use super::*;

impl Layout<'_> {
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
                    start: t.point,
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
            layout.attempts.get_mut().pass = self.attempts.borrow().pass;
            layout.attempts.get_mut().reversed = self.attempts.borrow().reversed;
            let tree = layout.tree(&remaining);
            self.attempts
                .borrow_mut()
                .append(layout.attempts.into_inner());
            plan.wires.extend(tree?.wires);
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
        let reject = |b: &Blocker| {
            let mut attempts = self.attempts.borrow_mut();
            attempts.record("stub", b.segment, 0, Some(b.reason));
            attempts.reject(b);
        };
        let p = terminal.point;
        if !routable(p) {
            return None;
        }
        let body = Rect::body(terminal.component);
        let mut directions = Facing::ALL;
        directions.sort_by_key(|dir| match dir {
            Facing::East => body.max.x.abs_diff(p.x),
            Facing::South => body.max.y.abs_diff(p.y),
            Facing::West => body.min.x.abs_diff(p.x),
            Facing::North => body.min.y.abs_diff(p.y),
        });
        let mut fallback = None;
        for dir in directions {
            let mut hugs = false;
            let step = dir.transform(Point::new(GRID, 0));
            let mut q = p;
            for length in 1..=4 {
                let previous = q;
                q = q + step;
                if !routable(q) {
                    break;
                }
                if let Some(mut blocker) = self.obstruction(previous, q) {
                    blocker.segment = (p, q);
                    reject(&blocker);
                    attempts::sample(blockers, &blocker);
                    break;
                }
                let mut rejection = Blocker {
                    reason: "body",
                    point: q,
                    segment: (p, q),
                    component: None,
                    wire: None,
                    foreign_net: None,
                    bounds: None,
                };
                hugs |= self.hugs_any_body(previous, q);
                if let Some(i) = self.blocking_bodies(previous, q).next() {
                    let (id, body) = self.bodies[i];
                    rejection.component = Some(id);
                    rejection.point = body.nearest(q);
                    rejection.bounds = Some((body.min, body.max));
                    reject(&rejection);
                    if blockers.len() < 8 {
                        blockers.push(rejection);
                    }
                    break;
                }
                if length < 2 {
                    continue;
                }
                let mut tunnel = Component::new(Kind::Tunnel, q);
                tunnel.label = label.into();
                tunnel.bits = bits;
                tunnel.facing = dir.next().next();
                let bounds = Rect::body(&tunnel);
                // Check the whole label footprint as well as the anchor. The
                // open stub may touch an existing conductor only at its root.
                let stub = Rect::new(p + dir.transform(Point::new(1, 0)), q);
                let touches = |r: Rect| r.touches(bounds) || r.touches(stub);
                if let Some(&(id, body)) = self.bodies.iter().find(|(_, b)| b.touches(bounds)) {
                    rejection.component = Some(id);
                    rejection.point = body.nearest(q);
                    rejection.bounds = Some((body.min, body.max));
                } else if let Some((&pin, &net)) =
                    self.pins.iter().find(|(pin, _)| stub.contains(**pin))
                {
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
                } else if let Some(&(a, b)) =
                    plan.wires.iter().find(|&&(a, b)| touches(Rect::new(a, b)))
                {
                    rejection.reason = "foreign_contact";
                    rejection.bounds = Some((a, b));
                    rejection.point = Rect::new(a, b).nearest(q);
                } else {
                    if hugs {
                        fallback.get_or_insert(tunnel);
                        break;
                    }
                    self.attempts.borrow_mut().record("stub", (p, q), 0, None);
                    return Some(tunnel);
                }
                reject(&rejection);
                if blockers.len() < 8 {
                    blockers.push(rejection);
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
}
