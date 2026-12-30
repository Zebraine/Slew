//! Circuit picking, snapping and preview gestures in world coordinates.
use super::{Editor, Gesture, ProjectObserver, Tool};
use crate::{
    Modifiers, PointF, RectF, SimulationAction, Vec2F, bounds,
    input::{CanvasInput, EditKey},
    plugins::keyboard::Focus,
};
use slew_core::{Circuit, GRID, Id, Kind, Point, plugin::api::presentation::Library};

pub(super) fn preferred_route_horizontal(
    c: &Circuit,
    start: Point,
    end: Point,
    flip: bool,
) -> bool {
    c.preferred_route_horizontal(start, end) ^ flip
}

impl<O: ProjectObserver> Editor<O> {
    fn nearest_port(&self, world: Vec2F, tolerance: f32) -> Option<(Id, Point)> {
        let distance = |p: Point| (bounds::pos(p).to_vec() - world).length_sq();
        self.session
            .circuit
            .components
            .iter()
            .flat_map(|c| c.ports().into_iter().map(move |p| (c.id, p)))
            .filter(|&(_, p)| distance(p) <= tolerance * tolerance)
            .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
    }
    pub fn port_at(&self, world: Vec2F, tolerance: f32) -> Option<Point> {
        self.nearest_port(world, tolerance).map(|(_, p)| p)
    }
    pub fn wire_at(&self, world: Vec2F, tolerance: f32) -> Option<Id> {
        self.session
            .circuit
            .wires
            .iter()
            .rev()
            .find(|w| bounds::wire_distance(**w, world) <= tolerance)
            .map(|w| w.id)
    }
    pub fn hit(&self, world: Vec2F, tolerance: f32) -> Option<Id> {
        let point = world.to_point();
        let mut underlay = None;
        for c in self.session.circuit.components.iter().rev() {
            if !self.base_visibility.shows(c.kind) {
                continue;
            }
            if matches!(c.kind, Kind::Frame | Kind::Callout) {
                if underlay.is_none() && self.annotation_hit(c, point, tolerance) {
                    underlay = Some(c.id);
                }
            } else if bounds::bounds(c).expand(tolerance * 0.3).contains(point) {
                return Some(c.id);
            }
        }
        self.wire_at(world, tolerance).or_else(|| {
            // A port halo can extend beyond its component body.
            underlay.map(|id| {
                self.nearest_port(world, tolerance)
                    .map_or(id, |(owner, _)| owner)
            })
        })
    }
    pub fn snap(&self, world: Vec2F, tolerance: f32) -> Point {
        self.port_at(world, tolerance)
            .unwrap_or(Point::snapped(world.x, world.y))
    }
    pub fn connection_point(&self, world: Vec2F, tolerance: f32) -> Point {
        if let Some(port) = self.port_at(world, tolerance) {
            return port;
        }
        let grid = Point::snapped(world.x, world.y);
        if let Some(id) = self.wire_at(world, tolerance)
            && let Some(w) = self.session.circuit.wires.iter().find(|w| w.id == id)
        {
            return Self::wire_anchor(*w, grid);
        }
        grid
    }

    pub(crate) fn wire_anchor(w: slew_core::Wire, grid: Point) -> Point {
        // Imported wires need not lie on the grid. Keep the anchor on the actual wire.
        if w.horizontal() {
            return Point::new(grid.x.clamp(w.a.x.min(w.b.x), w.a.x.max(w.b.x)), w.a.y);
        }
        Point::new(w.a.x, grid.y.clamp(w.a.y.min(w.b.y), w.a.y.max(w.b.y)))
    }

    pub fn focus_plugin_keyboard(&mut self, id: Id, libraries: &[Library]) -> bool {
        let Some(focus) = Focus::capture(&self.session, &self.simulation.view, id, libraries)
        else {
            return false;
        };
        self.simulation.plugin_keyboard = Some(focus);
        true
    }
    pub fn validate_plugin_keyboard(&mut self, libraries: &[Library]) {
        if self
            .simulation
            .plugin_keyboard
            .as_ref()
            .is_some_and(|focus| !focus.is_current(&self.session, &self.simulation.view, libraries))
        {
            self.simulation.release_keyboard();
        }
    }

    pub fn canvas_focus(&mut self, keyboard: bool, focused: bool, libraries: &[Library]) {
        self.validate_plugin_keyboard(libraries);
        if !keyboard
            || self.tool != Tool::Poke
            || !focused
            || self.simulation.keyboard_focus.is_some_and(|id| {
                !self
                    .session
                    .circuit
                    .component(id)
                    .is_some_and(|c| c.kind == Kind::Keyboard)
            })
        {
            self.simulation.release_keyboard();
        }
    }
    pub fn marquee(&self) -> Option<(PointF, PointF)> {
        if let Some(Gesture::Box { start, current, .. }) = &self.gesture {
            Some((*start, *current))
        } else {
            None
        }
    }
    pub fn preview_wire(&self, canvas: &CanvasInput) -> Option<(Point, Point, bool)> {
        let pointer = canvas.pointer;
        let tolerance = canvas.tolerance();
        let (a, b) = match &self.gesture {
            Some(Gesture::Wire { start, end }) => (*start, *end),
            _ => {
                let start = self.wire_start?;
                let p = pointer.filter(|p| canvas.hovered && canvas.rect.contains(*p))?;
                (start, self.connection_point(canvas.world(p), tolerance))
            }
        };
        Some((
            a,
            b,
            preferred_route_horizontal(&self.session.circuit, a, b, canvas.modifiers.shift),
        ))
    }
    /// Returns whether the frontend should request canvas keyboard focus.
    pub fn interact(&mut self, canvas: &CanvasInput, libraries: &[Library]) -> bool {
        let mut request_focus = false;
        let pointer = canvas.pointer;
        let tolerance = canvas.tolerance();
        let space = canvas.panning;
        if space {
            self.cancel_gesture();
            self.simulation.release_momentary();
        }
        if !canvas.blocked && !space {
            if self.tool == Tool::Poke
                && canvas.hovered
                && canvas.pressed
                && let Some(pos) = pointer
                && let Some(id) = self.hit(canvas.world(pos), tolerance)
                && self
                    .session
                    .circuit
                    .component(id)
                    .is_some_and(|c| c.kind == Kind::Button)
            {
                self.session.selection.clear();
                self.session.selection.insert(id);
                self.simulation.press_button(id);
            }
            if self.tool == Tool::Poke
                && canvas.hovered
                && canvas.pressed
                && let Some(pos) = pointer
                && let Some(id) = self.hit(canvas.world(pos), tolerance)
                && self.session.circuit.component(id).is_some_and(|c| {
                    c.kind == Kind::Joystick
                        && bounds::bounds(c).contains(canvas.world(pos).to_point())
                })
            {
                self.session.selection.clear();
                self.session.selection.insert(id);
                self.simulation.press_joystick(id);
            }
            if canvas.down
                && let Some(id) = self.simulation.held_joystick()
                && let Some(c) = self.session.circuit.component(id)
                && let Some(pos) = pointer
            {
                let world = canvas.world(pos);
                let center = c.joystick_center();
                self.simulation.move_joystick(Point::new(
                    (world.x - center.x as f32).round() as i32,
                    (world.y - center.y as f32).round() as i32,
                ));
            }

            if let Some(start) = canvas.drag_origin {
                self.commit_properties();
                self.start_drag(canvas, start);
            }
            if let Some(pos) = pointer {
                self.update_drag(canvas.world(pos), tolerance, canvas.modifiers.shift);
            }
            if canvas.drag_stopped {
                if matches!(self.gesture, Some(Gesture::PlaceAnnotation { .. }))
                    && let Some(pos) = pointer
                {
                    let world = canvas.world(pos);
                    self.place(Point::snapped(world.x, world.y));
                }
                match self.gesture.take() {
                    Some(
                        Gesture::Move { before, .. }
                        | Gesture::ResizeAnnotation { before, .. }
                        | Gesture::Endpoint { before, .. }
                        | Gesture::Slider { before, .. },
                    ) => self.record(before),
                    Some(Gesture::Wire { start, end })
                        if pointer.is_some_and(|p| canvas.rect.contains(p)) =>
                    {
                        self.add_route(start, end, canvas.modifiers.shift)
                    }
                    _ => {}
                }
            }
            if canvas.clicked
                && let Some(pos) = pointer
            {
                request_focus = self.click(
                    canvas.world(pos),
                    tolerance,
                    canvas.modifiers,
                    canvas.double_clicked,
                    libraries,
                );
            }
        }
        if canvas.secondary_clicked {
            let target = pointer.and_then(|p| self.hit(canvas.world(p), tolerance));
            if self.tool == Tool::Select {
                self.cancel_gesture();
                self.commit_properties();
                if !target.is_some_and(|id| self.session.selection.contains(&id)) {
                    self.session.selection.clear();
                    self.session.selection.extend(target);
                }
            }
            self.context_instance = target;
        }

        request_focus
    }
    fn start_drag(&mut self, canvas: &CanvasInput, start: PointF) {
        let tolerance = canvas.tolerance();
        let world = canvas.world(start);
        let snap = self.snap(world, tolerance);
        let hit = self.hit(world, tolerance);
        let ctrl = canvas.modifiers.ctrl;
        let hit_wire = hit.is_some_and(|id| self.session.circuit.component(id).is_none());
        let selected_endpoint = self
            .session
            .circuit
            .wires
            .iter()
            .filter(|w| self.session.selection.contains(&w.id))
            .find_map(|w| {
                if (canvas.screen(w.a) - start).length() <= 7.0 {
                    Some((*w, w.b))
                } else if (canvas.screen(w.b) - start).length() <= 7.0 {
                    Some((*w, w.a))
                } else {
                    None
                }
            });
        if self.is_read_only()
            && (self.tool != Tool::Select || hit.is_some() || selected_endpoint.is_some())
        {
            if self.tool != Tool::Poke
                || hit
                    .and_then(|id| self.session.circuit.component(id))
                    .is_some_and(|c| c.kind == Kind::Slider)
            {
                self.allow_edit();
            }
            return;
        }
        if matches!(self.tool, Tool::Place(Kind::Frame | Kind::Callout)) {
            self.gesture = Some(Gesture::PlaceAnnotation {
                start: Point::snapped(world.x, world.y),
            });
        } else if self.tool == Tool::Poke {
            if let Some(id) = hit
                && let Some(c) = self.session.circuit.component(id)
                && c.kind == Kind::Slider
                && (bounds::slider_knob(c) - world).length() <= tolerance
            {
                self.session.selection.clear();
                self.session.selection.insert(id);
                self.gesture = Some(Gesture::Slider {
                    id,
                    before: self.snapshot(),
                });
            }
        } else if let Some((id, handle)) = self.annotation_handle(hit, world, tolerance) {
            self.wire_start = None;
            self.gesture = Some(Gesture::ResizeAnnotation {
                id,
                handle,
                before: self.snapshot(),
            });
        } else if self.tool == Tool::Wire
            || (self.tool == Tool::Select
                && !ctrl
                && (self.wire_start.is_some()
                    || self.port_at(world, tolerance).is_some()
                    || (hit_wire && selected_endpoint.is_none())))
        {
            let start = self
                .wire_start
                .take()
                .unwrap_or_else(|| self.connection_point(world, tolerance));
            self.gesture = Some(Gesture::Wire { start, end: start });
        } else if self.tool == Tool::Select {
            self.wire_start = None;
            if let Some((wire, fixed)) = selected_endpoint.filter(|_| !ctrl) {
                self.gesture = Some(Gesture::Endpoint {
                    end: if wire.a == fixed { wire.b } else { wire.a },
                    before: self.snapshot(),
                    fixed,
                    id: wire.id,
                    flip: false,
                });
            } else if let Some(id) = hit {
                if !self.session.selection.contains(&id) {
                    if !canvas.modifiers.shift {
                        self.session.selection.clear();
                    }
                    self.session.selection.insert(id);
                }
                self.gesture = Some(Gesture::Move {
                    start: snap,
                    delta: Point::ZERO,
                    before: self.snapshot(),
                });
            } else {
                self.gesture = Some(Gesture::Box {
                    start: world.to_point(),
                    current: world.to_point(),
                    previous: self.session.selection.clone(),
                    additive: canvas.modifiers.shift,
                });
            }
        }
    }
    fn update_drag(&mut self, world: Vec2F, tolerance: f32, shift: bool) {
        let snap = match self.gesture {
            None | Some(Gesture::PlaceAnnotation { .. }) => return,
            Some(Gesture::Wire { .. } | Gesture::Endpoint { .. }) => {
                self.connection_point(world, tolerance)
            }
            _ => Point::snapped(world.x, world.y),
        };
        if let Some(gesture) = &mut self.gesture {
            match gesture {
                Gesture::PlaceAnnotation { .. } => {}
                Gesture::ResizeAnnotation { id, handle, .. } => {
                    if let Some(c) = self
                        .session
                        .circuit
                        .components
                        .iter_mut()
                        .find(|c| c.id == *id)
                    {
                        handle.resize(c, snap);
                    }
                }
                Gesture::Slider { id, .. } => {
                    if let Some(c) = self
                        .session
                        .circuit
                        .components
                        .iter_mut()
                        .find(|c| c.id == *id)
                    {
                        bounds::move_slider(c, world);
                    }
                }
                Gesture::Move {
                    start,
                    delta,
                    before,
                } => {
                    // Only reroute when the snapped preview actually moves.
                    let next = snap - *start;
                    if next != *delta {
                        *delta = next;
                        *self.session.circuit = before.circuit().clone();
                        self.session.circuit.move_selection_options(
                            &before.selection,
                            next,
                            self.wire_overlapping_ports,
                            |_| {},
                        );
                    }
                }
                Gesture::Box {
                    start,
                    current,
                    previous,
                    additive,
                } => {
                    *current = world.to_point();
                    let rect = RectF::from_points(*start, *current);
                    self.session.selection.clear();
                    if *additive {
                        self.session.selection.extend(previous.iter().copied());
                    }
                    for c in &self.session.circuit.components {
                        if self.marquee_hits(c, rect) {
                            self.session.selection.insert(c.id);
                        }
                    }
                    self.session.selection.extend(
                        self.session
                            .circuit
                            .wires
                            .iter()
                            .filter(|w| {
                                rect.intersects(
                                    RectF::from_points(bounds::pos(w.a), bounds::pos(w.b))
                                        .expand(1.0),
                                )
                            })
                            .map(|w| w.id),
                    );
                }
                Gesture::Wire { end, .. } => *end = snap,
                Gesture::Endpoint {
                    before,
                    fixed,
                    end,
                    id,
                    flip,
                } if snap != *end || *flip != shift => {
                    *flip = shift;
                    let horizontal =
                        preferred_route_horizontal(before.circuit(), *fixed, snap, shift);
                    *end = snap;
                    *self.session.circuit = before.circuit().clone();
                    self.session.circuit.wires.retain(|w| w.id != *id);
                    self.session.selection = self
                        .session
                        .circuit
                        .add_route(*fixed, snap, horizontal)
                        .into_iter()
                        .collect();
                }
                Gesture::Endpoint { .. } => {}
            }
        }
    }

    fn click(
        &mut self,
        world: Vec2F,
        tolerance: f32,
        modifiers: Modifiers,
        double_clicked: bool,
        libraries: &[Library],
    ) -> bool {
        let mut request_focus = false;
        let snap = self.snap(world, tolerance);
        match self.tool {
            Tool::Poke => {
                self.simulation.release_keyboard();
                self.session.selection.clear();
                if let Some(id) = self.hit(world, tolerance) {
                    self.session.selection.insert(id);
                    if self
                        .session
                        .circuit
                        .component(id)
                        .is_some_and(|c| c.kind == Kind::Keyboard)
                    {
                        self.simulation.keyboard_focus = Some(id);
                        request_focus = true;
                    }
                    if self.focus_plugin_keyboard(id, libraries) {
                        request_focus = true;
                    }
                    if self
                        .session
                        .circuit
                        .component(id)
                        .is_some_and(|c| c.kind == Kind::ResetPulse)
                    {
                        self.simulation
                            .actions
                            .push(SimulationAction::TriggerResetPulse { id });
                    } else if self.simulation.view.clocks.contains(&id) {
                        self.simulation
                            .actions
                            .push(SimulationAction::PokeClock { id });
                    } else if self
                        .session
                        .circuit
                        .component(id)
                        .is_some_and(|c| matches!(c.kind, Kind::FlipFlop(_) | Kind::Latch(_)))
                    {
                        self.simulation
                            .actions
                            .push(SimulationAction::ToggleStored { id });
                    }
                    if self
                        .session
                        .circuit
                        .component(id)
                        .is_some_and(|c| c.kind == Kind::DipSwitch)
                    {
                        if let Some(bit) = self
                            .session
                            .circuit
                            .component(id)
                            .and_then(|c| bounds::dip_bit(c, world))
                        {
                            self.simulation
                                .actions
                                .push(SimulationAction::ToggleInput { id, bit });
                        }
                    } else if let Some(input) = self.simulation.view.inputs.get(&id) {
                        if input.bits == 1 {
                            self.simulation
                                .actions
                                .push(SimulationAction::ToggleInput { id, bit: 0 });
                        } else {
                            self.simulation.focus_value = true;
                        }
                    }
                }
            }
            Tool::Place(Kind::Frame | Kind::Callout) => {
                self.place(Point::snapped(world.x, world.y))
            }
            Tool::Place(_) => self.place(snap),
            Tool::Wire => {
                if !self.allow_edit() {
                    return false;
                }
                let snap = self.connection_point(world, tolerance);
                if let Some(start) = self.wire_start.take() {
                    self.add_route(start, snap, modifiers.shift);
                } else {
                    self.wire_start = Some(snap);
                }
            }
            Tool::Select => {
                let hit = self.hit(world, tolerance);
                let wire = hit.is_some_and(|id| self.session.circuit.component(id).is_none());
                if !modifiers.ctrl && self.wire_start.is_some() {
                    let start = self.wire_start.take().unwrap();
                    self.add_route(
                        start,
                        self.connection_point(world, tolerance),
                        modifiers.shift,
                    );
                } else if !modifiers.ctrl && !modifiers.shift && wire && !self.is_read_only() {
                    self.commit_properties();
                    self.wire_start = Some(self.connection_point(world, tolerance));
                    self.session.selection.clear();
                } else {
                    self.wire_start = None;
                    if !modifiers.shift {
                        self.session.selection.clear();
                    }
                    if let Some(id) = hit {
                        if !self.session.selection.insert(id) {
                            self.session.selection.remove(&id);
                        }
                        if double_clicked && self.session.circuit.component(id).is_some() {
                            if matches!(
                                self.session.circuit.component(id).map(|c| c.kind),
                                Some(Kind::Subcircuit(_))
                            ) {
                                self.open_instance = Some(id);
                            } else {
                                self.focus_text = true;
                            }
                        }
                    }
                }
            }
        }

        request_focus
    }
    pub fn edit_keys(&mut self, modifiers: Modifiers, mut consume: impl FnMut(EditKey) -> bool) {
        if self.session.selection.len() == 1
            && let Some(&id) = self.session.selection.first()
            && self.simulation.view.inputs.contains_key(&id)
        {
            for (key, value) in [(EditKey::Zero, 0), (EditKey::One, 1)] {
                if consume(key) {
                    self.simulation
                        .actions
                        .push(SimulationAction::SetInput { id, value });
                }
            }
        }
        if consume(EditKey::Escape) {
            self.simulation.release_momentary();
            self.cancel_gesture();
            self.tool = Tool::Select;
            return;
        }
        if consume(EditKey::Delete) || consume(EditKey::Backspace) {
            self.delete();
        }
        if !(modifiers.command || modifiers.alt) {
            for (key, delta) in [
                (EditKey::Left, Point::new(-GRID, 0)),
                (EditKey::Right, Point::new(GRID, 0)),
                (EditKey::Up, Point::new(0, -GRID)),
                (EditKey::Down, Point::new(0, GRID)),
            ] {
                if consume(key) {
                    self.nudge(delta);
                }
            }
        }
    }
}
