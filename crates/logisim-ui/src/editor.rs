//! Editing transactions and gestures. Simulation is deliberately separate.
use crate::shortcuts::ShortcutCaptions as _;
use crate::{i18n::tr, tf};

use crate::{
    canvas::Canvas,
    drawing,
    simulation::{SimulationAction, SimulationUi},
};

use egui::{Key, Modifiers, PointerButton, Pos2, Rect, Response, Ui, Vec2};
use logisim_core::{Circuit, Component, GRID, Gate, GateSize, Id, Kind, Point, Project};
use std::collections::BTreeSet;

mod signals;
use logisim_editor::History;
pub(crate) use logisim_editor::{EditSession, Snapshot};

pub(crate) const CLIPBOARD_MARKER: &str = "logisim-rs selection (paste into the same window)";

pub(crate) fn supported_gate_size(gate: Gate, size: GateSize) -> GateSize {
    match (gate, size) {
        (Gate::Buffer, _) | (Gate::Not, GateSize::Medium) => GateSize::Narrow,
        _ => size,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tool {
    #[default]
    Select,
    Wire,
    Poke,
    Place(Kind),
}
enum Gesture {
    Slider {
        id: Id,
        before: Snapshot,
    },
    Move {
        start: Point,
        delta: Point,
        before: Snapshot,
    },
    Box {
        start: Pos2,
        current: Pos2,
        previous: BTreeSet<Id>,
        additive: bool,
    },
    Wire {
        start: Point,
        end: Point,
        horizontal: bool,
    },
    Endpoint {
        end: Point,
        before: Snapshot,
        fixed: Point,
        id: Id,
        horizontal: bool,
    },
}

pub(crate) struct Editor {
    pub session: EditSession,
    history: History,
    pub open_instance: Option<Id>,
    pub analyze_circuit: Option<Id>,
    context_instance: Option<Id>,
    pub project_error: Option<String>,
    pub tool: Tool,
    pub display: crate::settings::EditorDisplay,
    placement_defaults: crate::settings::PlacementDefaults,
    // The initial fallback template has never been selected from the catalogue.
    template_chosen: bool,
    // The current template stays in its own field; this holds the other used kinds.
    remembered_templates: Option<Vec<Component>>,
    pub template: Component,
    pub memory_target: Option<(bool, Id)>,
    pub pla_target: Option<(bool, Id)>,
    pub focus_text: bool,
    pub simulation: SimulationUi,
    clipboard: Option<Circuit>,
    publish_clipboard: bool,
    paste_count: i32,
    gesture: Option<Gesture>,
    wire_start: Option<Point>,
    pub thumbnails: drawing::thumbnails::Thumbnails,
    drawing_cache: drawing::CircuitCache,
}
impl Default for Editor {
    fn default() -> Self {
        Self::new(Project::default(), crate::Settings::default())
    }
}
impl Editor {
    pub fn new(project: Project, settings: crate::Settings) -> Self {
        Self {
            session: EditSession::new(project),
            display: settings.editor_display(),
            placement_defaults: settings.placement_defaults(),
            template_chosen: false,
            remembered_templates: settings.remember_last_properties.then(Vec::new),
            history: History::default(),
            open_instance: None,
            analyze_circuit: None,
            context_instance: None,
            project_error: None,
            tool: Tool::Select,
            template: Component::new(Kind::Gate(Gate::And), Point::ZERO),
            memory_target: None,
            pla_target: None,
            focus_text: false,
            simulation: SimulationUi::default(),
            clipboard: None,
            publish_clipboard: false,
            paste_count: 0,
            gesture: None,
            wire_start: None,
            thumbnails: Default::default(),
            drawing_cache: drawing::CircuitCache::default(),
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.session.snapshot()
    }
    fn restore(&mut self, state: Snapshot) {
        self.thumbnails
            .advance(&self.session.project, &state.project);
        self.session.restore(state);
        if let Tool::Place(Kind::Subcircuit(id)) = self.tool
            && !self
                .session
                .project
                .can_instantiate(self.session.context.active, id)
        {
            self.tool = Tool::Select;
        }
    }
    pub fn record(&mut self, before: Snapshot) {
        self.sync_project();
        self.session.normalize_wires_since(&before);
        self.thumbnails
            .advance(&before.project, &self.session.project);
        self.history.record(before, &self.session);
    }
    pub fn sync_after_frame(&mut self) {
        // The working circuit previews connected geometry. Only release publishes it via
        // record(), so simulation, autosave and history all see the same completed edit.
        if !matches!(
            self.gesture,
            Some(Gesture::Move { .. } | Gesture::Endpoint { .. })
        ) {
            self.sync_project();
        }
    }

    pub fn selected_wire_net_size(&mut self) -> usize {
        self.drawing_cache
            .synchronize(&self.session.circuit, &self.session.selection);
        self.drawing_cache.selected_net.len()
    }

    pub fn set_main_circuit(&mut self, id: Id) {
        if self.session.project.main != id && self.session.project.circuit(id).is_some() {
            let before = self.snapshot();
            self.session.project.main = id;
            // Only project metadata changed. The active working copy needs no wire normalization.
            self.history.record(before, &self.session);
        }
    }
    pub fn commit_properties(&mut self) {
        if let Some(before) = self.history.take_properties() {
            self.record(before);
        }
    }
    pub fn update_circuit_label(&mut self, label: logisim_core::CircuitLabel) {
        if self.session.circuit.label == label {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session.circuit.label = label;
    }
    pub fn update_appearance(&mut self, appearance: logisim_core::Appearance) {
        if self.session.circuit.appearance.as_ref() == Some(&appearance) {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session.circuit.appearance = Some(appearance);
    }
    pub fn update_property(&mut self, component: Component) {
        if self.session.circuit.component(component.id) == Some(&component) {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session.circuit.replace_component(component);
    }
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }
    pub fn can_paste(&self) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|c| self.allowed_components(c))
    }
    fn allowed_components(&self, circuit: &Circuit) -> bool {
        circuit.components.iter().all(|c| !matches!(c.kind,Kind::Subcircuit(id) if !self.session.project.can_instantiate(self.session.context.active,id)))
    }
    pub fn can_rotate(&self) -> bool {
        if let Tool::Place(kind) = self.tool {
            kind.rotatable()
        } else {
            self.session
                .circuit
                .components
                .iter()
                .any(|c| self.session.selection.contains(&c.id) && c.kind.rotatable())
        }
    }
    pub fn undo(&mut self) {
        self.cancel_gesture();
        self.commit_properties();
        if let Some(snapshot) = self.history.undo() {
            self.restore(snapshot);
        }
    }
    pub fn redo(&mut self) {
        self.cancel_gesture();
        self.commit_properties();
        if let Some(snapshot) = self.history.redo() {
            self.restore(snapshot);
        }
    }
    pub fn cancel_slider(&mut self) {
        if matches!(self.gesture, Some(Gesture::Slider { .. })) {
            self.cancel_gesture();
        }
    }
    pub fn cancel_gesture(&mut self) {
        match self.gesture.take() {
            Some(
                Gesture::Move { before, .. }
                | Gesture::Endpoint { before, .. }
                | Gesture::Slider { before, .. },
            ) => self.restore(before),
            Some(Gesture::Box { previous, .. }) => self.session.selection = previous,
            _ => {}
        }
        self.wire_start = None;
    }
    pub fn configure_placement(
        &mut self,
        defaults: crate::settings::PlacementDefaults,
        remember: bool,
    ) {
        self.placement_defaults = defaults;
        if remember {
            self.remembered_templates.get_or_insert_with(Vec::new);
        } else {
            self.remembered_templates = None;
        }
    }

    fn remember_template(&mut self, template: Component, chosen: bool) {
        if chosen
            && !matches!(template.kind, Kind::Plugin | Kind::Subcircuit(_))
            && let Some(memory) = &mut self.remembered_templates
        {
            memory.push(template);
        }
    }

    pub fn replace_document(&mut self, project: Project, settings: crate::Settings) {
        let old = std::mem::replace(self, Self::new(project, settings));
        if settings.remember_last_properties {
            self.remembered_templates = Some(old.remembered_templates.unwrap_or_default());
            self.remember_template(old.template, old.template_chosen);
        }
    }

    fn placement_template(&mut self, kind: Kind) -> Component {
        if let Some(memory) = &mut self.remembered_templates
            && let Some(index) = memory.iter().position(|template| template.kind == kind)
        {
            return memory.swap_remove(index);
        }
        let mut template = match kind {
            Kind::Subcircuit(id) => self
                .session
                .project
                .instance(id, Point::ZERO)
                .unwrap_or_else(|| Component::new(kind, Point::ZERO)),
            _ => Component::new(kind, Point::ZERO),
        };
        match kind {
            Kind::Pin => template.bits = self.placement_defaults.pin_bits,
            Kind::Probe => template.radix = self.placement_defaults.probe_radix,
            Kind::Gate(gate) => {
                template.gate_options.size =
                    supported_gate_size(gate, self.placement_defaults.gate_size);
                if !gate.unary() {
                    template.gate_options.inputs =
                        self.placement_defaults.gate_inputs.min(Gate::MAX_INPUTS);
                }
            }
            Kind::Parity(_) => {
                template.parity.size = self.placement_defaults.gate_size;
                template.parity.inputs = self.placement_defaults.gate_inputs;
            }
            Kind::Tunnel => template.bits = self.placement_defaults.tunnel_bits,
            _ => {}
        }
        self.with_default_font(template)
    }

    fn with_default_font(&self, mut template: Component) -> Component {
        if template.kind.has_label() {
            let defaults = self.placement_defaults;
            defaults
                .font_family
                .family()
                .clone_into(&mut template.font.family);
            template.font.bold = defaults.font_bold;
            template.font.italic = defaults.font_italic;
            if let Some(size) = defaults.font_size {
                template.font.size = size;
            }
        }
        template
    }

    pub fn set_plugin_tool(&mut self, plugin: logisim_core::plugin::api::Component) {
        self.set_tool(Tool::Place(Kind::Plugin));
        self.template = self.with_default_font(Component::from_plugin(plugin, Point::ZERO));
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.simulation.release_keyboard();
        self.simulation.release_momentary();
        self.cancel_gesture();
        self.commit_properties();
        self.tool = tool;
        if let Tool::Place(kind) = tool {
            if !self.template_chosen || self.template.kind != kind {
                let next = self.placement_template(kind);
                let previous = std::mem::replace(&mut self.template, next);
                self.remember_template(previous, self.template_chosen);
                self.template_chosen = true;
            }
            self.session.selection.clear();
        }
    }
    pub fn delete(&mut self) {
        self.cancel_gesture();
        self.commit_properties();
        let before = self.snapshot();
        self.session.circuit.remove(&self.session.selection);
        self.session.selection.clear();
        self.record(before);
    }
    pub fn select_all(&mut self) {
        self.cancel_gesture();
        self.session.selection = self.session.circuit.ids();
        self.tool = Tool::Select;
    }
    fn selected_copy(&self) -> Circuit {
        let mut clip = self.session.circuit.clone();
        clip.components
            .retain(|c| self.session.selection.contains(&c.id));
        clip.wires
            .retain(|w| self.session.selection.contains(&w.id));
        clip
    }
    pub fn copy(&mut self) {
        self.commit_properties();
        if !self.session.selection.is_empty() {
            self.clipboard = Some(self.selected_copy());
            self.publish_clipboard = true;
            self.paste_count = 0;
        }
    }
    pub fn cut(&mut self) {
        self.copy();
        self.delete();
    }
    fn paste_circuit(&mut self, clip: Circuit, offset: Point) {
        if !self.allowed_components(&clip) {
            self.project_error =
                Some("Pasting would create a missing or recursive subcircuit.".into());
            return;
        }
        self.cancel_gesture();
        self.commit_properties();
        let before = self.snapshot();
        self.session.selection.clear();
        for mut c in clip.components {
            c.position = c.position + offset;
            self.session
                .selection
                .insert(self.session.circuit.add_component(c));
        }
        for w in clip.wires {
            if let Some(id) = self.session.circuit.add_wire(w.a + offset, w.b + offset) {
                self.session.selection.insert(id);
            }
        }
        self.tool = Tool::Select;
        self.record(before);
    }
    pub fn paste(&mut self) {
        if let Some(clip) = self.clipboard.clone() {
            self.paste_count += 1;
            self.paste_circuit(
                clip,
                Point::new(self.paste_count * GRID, self.paste_count * GRID),
            );
        }
    }
    pub fn duplicate(&mut self) {
        if !self.session.selection.is_empty() {
            self.paste_circuit(self.selected_copy(), Point::new(GRID, GRID));
        }
    }
    pub fn rotate(&mut self) {
        if !self.can_rotate() {
            return;
        }
        if let Tool::Place(_) = self.tool {
            self.template.facing = self.template.facing.next();
            return;
        }
        self.cancel_gesture();
        self.commit_properties();
        let before = self.snapshot();
        let changes: Vec<_> = self
            .session
            .circuit
            .components
            .iter()
            .filter(|c| self.session.selection.contains(&c.id) && c.kind.rotatable())
            .cloned()
            .collect();
        for mut c in changes {
            c.facing = c.facing.next();
            self.session.circuit.replace_component(c);
        }
        self.record(before);
    }
    fn nudge(&mut self, delta: Point) {
        self.commit_properties();
        let before = self.snapshot();
        self.session
            .circuit
            .move_selection(&self.session.selection, delta);
        self.record(before);
    }
    pub fn place(&mut self, at: Point) {
        if let Kind::Subcircuit(id) = self.template.kind
            && !self
                .session
                .project
                .can_instantiate(self.session.context.active, id)
        {
            self.project_error =
                Some("A circuit cannot contain itself, directly or indirectly.".into());
            return;
        }
        self.commit_properties();
        let before = self.snapshot();
        let mut c = self.template.clone();
        c.position = at;
        self.focus_text = c.kind == Kind::Text;
        self.session.selection = BTreeSet::from([self.session.circuit.add_component(c)]);
        self.tool = Tool::Select;
        self.record(before);
    }
    fn add_route(&mut self, a: Point, b: Point, horizontal: bool) {
        let before = self.snapshot();
        self.session.selection = self
            .session
            .circuit
            .add_route(a, b, horizontal)
            .into_iter()
            .collect();
        self.record(before);
    }
    fn port_at(&self, world: Vec2, tolerance: f32) -> Option<Point> {
        self.session
            .circuit
            .components
            .iter()
            .flat_map(Component::ports)
            .filter(|p| (Vec2::new(p.x as f32, p.y as f32) - world).length() <= tolerance)
            .min_by(|a, b| {
                let dist = |p: &Point| (Vec2::new(p.x as f32, p.y as f32) - world).length_sq();
                dist(a).total_cmp(&dist(b))
            })
    }
    fn wire_at(&self, world: Vec2, tolerance: f32) -> Option<Id> {
        self.session
            .circuit
            .wires
            .iter()
            .rev()
            .find(|w| drawing::wire_distance(**w, world) <= tolerance)
            .map(|w| w.id)
    }
    fn hit(&self, world: Vec2, tolerance: f32) -> Option<Id> {
        self.session
            .circuit
            .components
            .iter()
            .rev()
            .find(|c| {
                drawing::bounds(c)
                    .expand(tolerance * 0.3)
                    .contains(world.to_pos2())
            })
            .map(|c| c.id)
            .or_else(|| self.wire_at(world, tolerance))
    }
    fn snap(&self, world: Vec2, tolerance: f32) -> Point {
        self.port_at(world, tolerance)
            .unwrap_or(Point::snapped(world.x, world.y))
    }
    fn connection_point(&self, world: Vec2, tolerance: f32) -> Point {
        if let Some(port) = self.port_at(world, tolerance) {
            return port;
        }
        let grid = Point::snapped(world.x, world.y);
        if let Some(id) = self.wire_at(world, tolerance)
            && let Some(w) = self.session.circuit.wires.iter().find(|w| w.id == id)
        {
            // Imported wires need not lie on the grid. Keep the anchor on the actual wire.
            if w.horizontal() {
                return Point::new(grid.x.clamp(w.a.x.min(w.b.x), w.a.x.max(w.b.x)), w.a.y);
            }
            return Point::new(w.a.x, grid.y.clamp(w.a.y.min(w.b.y), w.a.y.max(w.b.y)));
        }
        grid
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        response: &Response,
        libraries: &[logisim_core::plugin::api::presentation::Library],
        preferences: &mut crate::Settings,
    ) {
        self.validate_plugin_keyboard(libraries);
        let keyboard = ui.is_enabled()
            && !crate::shortcuts::popup_open(ui.ctx())
            && (response.has_focus()
                || (response.hovered() && !ui.ctx().egui_wants_keyboard_input()));
        if !keyboard
            || self.tool != Tool::Poke
            || ui.input(|i| !i.focused)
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
        if keyboard {
            if self.simulation.plugin_keyboard.is_some() {
                self.simulation.plugin_keyboard_input(ui);
            } else if let Some(id) = self.simulation.keyboard_focus {
                if !crate::terminal::input(ui, id, &mut self.simulation.actions) {
                    self.simulation.release_keyboard();
                }
            } else {
                self.shortcuts(ui);
            }
        }
        let space = !self.simulation.typing() && ui.input(|i| i.key_down(Key::Space));
        if space {
            self.cancel_gesture();
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let tolerance = 7.0 / canvas.camera.zoom;
        if space {
            self.simulation.release_momentary();
        }
        if ui.is_enabled() && !space && !crate::shortcuts::popup_open(ui.ctx()) {
            if self.tool == Tool::Poke
                && response.hovered()
                && ui.input(|i| i.focused && i.pointer.primary_pressed())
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
                && response.hovered()
                && ui.input(|i| i.focused && i.pointer.primary_pressed())
                && let Some(pos) = pointer
                && let Some(id) = self.hit(canvas.world(pos), tolerance)
                && self.session.circuit.component(id).is_some_and(|c| {
                    c.kind == Kind::Joystick
                        && crate::drawing::bounds(c).contains(canvas.world(pos).to_pos2())
                })
            {
                self.session.selection.clear();
                self.session.selection.insert(id);
                self.simulation.press_joystick(id);
            }
            if ui.input(|i| i.focused && i.pointer.primary_down())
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
            if response.drag_started_by(PointerButton::Primary) {
                self.commit_properties();
                if let Some(start) = ui.input(|i| i.pointer.press_origin()) {
                    let world = canvas.world(start);
                    let snap = self.snap(world, tolerance);
                    let hit = self.hit(world, tolerance);
                    let ctrl = ui.input(|i| i.modifiers.ctrl);
                    let hit_wire =
                        hit.is_some_and(|id| self.session.circuit.component(id).is_none());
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
                    if self.tool == Tool::Poke {
                        if let Some(id) = hit
                            && let Some(c) = self.session.circuit.component(id)
                            && c.kind == Kind::Slider
                            && (crate::io::slider_knob(c) - world).length() <= tolerance
                        {
                            self.session.selection.clear();
                            self.session.selection.insert(id);
                            self.gesture = Some(Gesture::Slider {
                                id,
                                before: self.snapshot(),
                            });
                        }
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
                        self.gesture = Some(Gesture::Wire {
                            start,
                            end: start,
                            horizontal: true,
                        });
                    } else if self.tool == Tool::Select {
                        self.wire_start = None;
                        if let Some((wire, fixed)) = selected_endpoint.filter(|_| !ctrl) {
                            self.gesture = Some(Gesture::Endpoint {
                                end: if wire.a == fixed { wire.b } else { wire.a },
                                before: self.snapshot(),
                                fixed,
                                id: wire.id,
                                horizontal: wire.horizontal(),
                            });
                        } else if let Some(id) = hit {
                            if !self.session.selection.contains(&id) {
                                if !ui.input(|i| i.modifiers.shift) {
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
                                start: world.to_pos2(),
                                current: world.to_pos2(),
                                previous: self.session.selection.clone(),
                                additive: ui.input(|i| i.modifiers.shift),
                            });
                        }
                    }
                }
            }
            if let Some(pos) = pointer {
                let world = canvas.world(pos);
                let snap = self.connection_point(world, tolerance);
                if let Some(gesture) = &mut self.gesture {
                    match gesture {
                        Gesture::Slider { id, .. } => {
                            if let Some(c) = self
                                .session
                                .circuit
                                .components
                                .iter_mut()
                                .find(|c| c.id == *id)
                            {
                                crate::io::move_slider(c, world);
                            }
                        }
                        Gesture::Move {
                            start,
                            delta,
                            before,
                        } => {
                            // Only reroute when the snapped preview actually moves.
                            let next = Point::snapped(world.x, world.y) - *start;
                            if next != *delta {
                                *delta = next;
                                self.session.circuit = before.circuit().clone();
                                self.session.circuit.move_selection(&before.selection, next);
                            }
                        }
                        Gesture::Box {
                            start,
                            current,
                            previous,
                            additive,
                        } => {
                            *current = world.to_pos2();
                            let rect = Rect::from_two_pos(*start, *current);
                            self.session.selection.clear();
                            if *additive {
                                self.session.selection.extend(previous.iter().copied());
                            }
                            self.session.selection.extend(
                                self.session
                                    .circuit
                                    .components
                                    .iter()
                                    .filter(|c| rect.intersects(drawing::bounds(c)))
                                    .map(|c| c.id),
                            );
                            self.session.selection.extend(
                                self.session
                                    .circuit
                                    .wires
                                    .iter()
                                    .filter(|w| {
                                        rect.intersects(
                                            Rect::from_two_pos(
                                                drawing::pos(w.a),
                                                drawing::pos(w.b),
                                            )
                                            .expand(1.0),
                                        )
                                    })
                                    .map(|w| w.id),
                            );
                        }
                        Gesture::Wire {
                            end, horizontal, ..
                        } => {
                            *end = snap;
                            *horizontal = !ui.input(|i| i.modifiers.shift);
                        }
                        Gesture::Endpoint {
                            before,
                            fixed,
                            end,
                            id,
                            horizontal,
                        } if snap != *end => {
                            *end = snap;
                            self.session.circuit = before.circuit().clone();
                            self.session.circuit.wires.retain(|w| w.id != *id);
                            self.session.selection = self
                                .session
                                .circuit
                                .add_route(*fixed, snap, *horizontal)
                                .into_iter()
                                .collect();
                        }
                        Gesture::Endpoint { .. } => {}
                    }
                }
            }
            if response.drag_stopped_by(PointerButton::Primary) {
                match self.gesture.take() {
                    Some(
                        Gesture::Move { before, .. }
                        | Gesture::Endpoint { before, .. }
                        | Gesture::Slider { before, .. },
                    ) => self.record(before),
                    Some(Gesture::Wire {
                        start,
                        end,
                        horizontal,
                    }) if pointer.is_some_and(|p| canvas.rect.contains(p)) => {
                        self.add_route(start, end, horizontal)
                    }
                    _ => {}
                }
            }
            if response.clicked_by(PointerButton::Primary)
                && let Some(pos) = pointer
            {
                let world = canvas.world(pos);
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
                                response.request_focus();
                            }
                            if self.focus_plugin_keyboard(id, libraries) {
                                response.request_focus();
                            }
                            if self.simulation.view.clocks.contains(&id) {
                                self.simulation
                                    .actions
                                    .push(SimulationAction::PokeClock { id });
                            } else if self.session.circuit.component(id).is_some_and(|c| {
                                matches!(c.kind, Kind::FlipFlop(_) | Kind::Latch(_))
                            }) {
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
                                    .and_then(|c| crate::io::dip_bit(c, world))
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
                    Tool::Place(_) => self.place(snap),
                    Tool::Wire => {
                        let snap = self.connection_point(world, tolerance);
                        if let Some(start) = self.wire_start.take() {
                            self.add_route(start, snap, !ui.input(|i| i.modifiers.shift));
                        } else {
                            self.wire_start = Some(snap);
                        }
                    }
                    Tool::Select => {
                        let modifiers = ui.input(|i| i.modifiers);
                        let hit = self.hit(world, tolerance);
                        let wire =
                            hit.is_some_and(|id| self.session.circuit.component(id).is_none());
                        if !modifiers.ctrl && self.wire_start.is_some() {
                            let start = self.wire_start.take().unwrap();
                            self.add_route(
                                start,
                                self.connection_point(world, tolerance),
                                !modifiers.shift,
                            );
                        } else if !modifiers.ctrl && !modifiers.shift && wire {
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
                                if response.double_clicked()
                                    && self.session.circuit.component(id).is_some()
                                {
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
            }
        }
        if response.hovered()
            && let Some(pointer) = pointer
        {
            self.signal_hover(response, canvas.world(pointer), tolerance, libraries);
        }
        if response.secondary_clicked() {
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
        response.context_menu(|ui| {
            if let Some(id) = self.context_instance
                && let Some(c) = self.session.circuit.component(id)
                && let Kind::Subcircuit(target) = c.kind
            {
                if ui.button(tf!("View {}", c.interface.name)).clicked() {
                    self.open_instance = Some(id);
                    ui.close();
                }
                if ui.button(tr("Analyze Circuit…")).clicked() {
                    self.analyze_circuit = Some(target);
                    ui.close();
                }
            }

            if ui
                .add_enabled(
                    self.can_rotate(),
                    egui::Button::new(
                        preferences
                            .shortcuts
                            .caption(crate::shortcuts::Command::ToolRotate, ui),
                    ),
                )
                .clicked()
            {
                self.rotate();
                ui.close();
            }
            if ui
                .add_enabled(
                    !self.session.selection.is_empty(),
                    egui::Button::new(
                        preferences
                            .shortcuts
                            .caption(crate::shortcuts::Command::Duplicate, ui),
                    ),
                )
                .clicked()
            {
                self.duplicate();
                ui.close();
            }
            if ui
                .add_enabled(
                    !self.session.selection.is_empty(),
                    egui::Button::new(tr("Delete")),
                )
                .clicked()
            {
                self.delete();
                ui.close();
            }
            ui.separator();
            if ui.button(tr("Reset canvas")).clicked() {
                canvas.reset();
                ui.close();
            }
            if ui.button(tr("Actual size · 100%")).clicked() {
                canvas.set_zoom(1.0);
                ui.close();
            }
            ui.checkbox(&mut preferences.show_grid, tr("Show grid"));
        });
        if self.publish_clipboard {
            ui.ctx().copy_text(CLIPBOARD_MARKER.to_owned());
            self.publish_clipboard = false;
        }
        let capture = self.simulation.plugin_keyboard.is_some();
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: capture,
                    vertical_arrows: capture,
                    tab: capture,
                    escape: capture,
                },
            )
        });
        let painter = ui.painter_at(canvas.rect);
        self.simulation.view.keyboard_focus = self.simulation.keyboard_focus.or_else(|| {
            self.simulation
                .plugin_keyboard
                .as_ref()
                .map(|f| f.target.id)
        });
        drawing::circuit(
            &painter,
            canvas,
            &self.session.circuit,
            &self.session.selection,
            &self.simulation.view,
            &mut self.drawing_cache,
            self.display,
        );
        if let Some(Gesture::Box { start, current, .. }) = &self.gesture {
            let rect = Rect::from_two_pos(
                canvas.screen_vec(start.to_vec2()),
                canvas.screen_vec(current.to_vec2()),
            );
            painter.rect_filled(
                rect,
                0,
                crate::theme::colors(painter.ctx())
                    .base
                    .gamma_multiply(0.08),
            );
            painter.rect_stroke(
                rect,
                0,
                egui::Stroke::new(1.0, crate::theme::colors(painter.ctx()).base),
                egui::StrokeKind::Inside,
            );
        }
        let preview_wire = match &self.gesture {
            Some(Gesture::Wire {
                start,
                end,
                horizontal,
            }) => Some((*start, *end, *horizontal)),
            _ => pointer
                .filter(|p| response.hovered() && canvas.rect.contains(*p))
                .and_then(|p| {
                    self.wire_start.map(|a| {
                        (
                            a,
                            self.connection_point(canvas.world(p), tolerance),
                            !ui.input(|i| i.modifiers.shift),
                        )
                    })
                }),
        };
        if let Some((a, b, horizontal)) = preview_wire {
            for pair in Circuit::route(a, b, horizontal).windows(2) {
                painter.line_segment(
                    [canvas.screen(pair[0]), canvas.screen(pair[1])],
                    egui::Stroke::new(2.0, crate::theme::colors(painter.ctx()).base),
                );
            }
        }
        if response.hovered()
            && !space
            && !crate::shortcuts::popup_open(ui.ctx())
            && let Some(pos) = pointer
        {
            let world = canvas.world(pos);
            if let Tool::Place(_) = self.tool {
                let mut ghost = self.template.clone();
                ghost.position = self.snap(world, tolerance);
                drawing::component(&painter, canvas, &ghost, false, true, None, None);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            } else if self.tool == Tool::Poke {
                if self.hit(world, tolerance).is_some() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            } else if self.tool == Tool::Select
                && ui.input(|i| i.modifiers.ctrl)
                && self.hit(world, tolerance).is_some()
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            } else if self.port_at(world, tolerance).is_some()
                || self.wire_at(world, tolerance).is_some()
            {
                let port = self.connection_point(world, tolerance);
                painter.circle_stroke(
                    canvas.screen(port),
                    6.0,
                    egui::Stroke::new(1.5, crate::theme::colors(painter.ctx()).base),
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            } else if self.tool == Tool::Wire {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
        }
    }
    fn shortcuts(&mut self, ui: &mut Ui) {
        self.simulation.input_shortcuts(ui, &self.session.selection);
        let consume = |key, modifiers| ui.input_mut(|i| i.consume_key(modifiers, key));
        if consume(Key::Escape, Modifiers::NONE) {
            self.simulation.release_momentary();
            self.cancel_gesture();
            self.tool = Tool::Select;
            return;
        }
        if consume(Key::Delete, Modifiers::NONE) || consume(Key::Backspace, Modifiers::NONE) {
            self.delete();
        }
        if !ui.input(|i| i.modifiers.command || i.modifiers.alt) {
            for (key, delta) in [
                (Key::ArrowLeft, Point::new(-GRID, 0)),
                (Key::ArrowRight, Point::new(GRID, 0)),
                (Key::ArrowUp, Point::new(0, -GRID)),
                (Key::ArrowDown, Point::new(0, GRID)),
            ] {
                if consume(key, Modifiers::NONE) {
                    self.nudge(delta);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
