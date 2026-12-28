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
        for t in terminals {
            // Prefer the requested terminal. An already wired group may have
            // another accessible terminal even if this one is boxed in.
            let Some((start, tunnel)) = std::iter::once(*t)
                .chain(
                    self.nets
                        .terminals
                        .iter()
                        .filter(|p| p.net == t.net && p.point != t.point),
                )
                .find_map(|p| self.stub(p, &label, bits, &plan).map(|c| (p.point, c)))
            else {
                if allow_taps {
                    continue;
                }
                return Err(RouteError::Blocked);
            };
            plan.wires.push((start, tunnel.position));
            plan.tunnels.push(tunnel);
        }
        // In auto mode, a crowded terminal can still reach a nearby stub
        // by wire. Place the stubs first so their entire label footprints
        // become obstacles and all their anchors form one logical trunk.
        if plan.tunnels.len() != terminals.len() {
            if plan.tunnels.len() < 2 {
                return Err(RouteError::Blocked);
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
            let (remaining, _) = resolve(&nets, &endpoints, None, None)?;
            let mut layout = Layout::new(&c, &nets);
            layout.costs = self.costs;
            plan.wires.extend(layout.tree(&remaining)?.wires);
        }
        Ok(plan)
    }

    fn stub(
        &self,
        terminal: &Terminal<'_>,
        label: &str,
        bits: u8,
        plan: &Route,
    ) -> Option<Component> {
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
        for dir in directions {
            let step = dir.transform(Point::new(GRID, 0));
            let mut q = p;
            for length in 1..=4 {
                let previous = q;
                q = q + step;
                if !routable(q) || !self.clears_bodies(previous, q) {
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
                if self.bodies.iter().any(|(_, b)| b.touches(bounds))
                    || self.pins.keys().any(|&pin| stub.contains(pin))
                    || self
                        .circuit
                        .wires
                        .iter()
                        .any(|w| touches(Rect::new(w.a, w.b)))
                    || plan.tunnels.iter().any(|t| touches(Rect::body(t)))
                    || plan.wires.iter().any(|&(a, b)| touches(Rect::new(a, b)))
                {
                    continue;
                }
                return Some(tunnel);
            }
        }
        None
    }
}
