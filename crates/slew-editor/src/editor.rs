//! Working copy and shared editing transactions.
pub mod history;
pub mod session;

pub use history::History;
pub use session::{Context, EditSession, Snapshot};

use crate::{BaseVisibility, PointF, RectF, Vec2F, bounds, simulation::SimulationControls};
use slew_core::{Circuit, Component, GRID, Gate, GateSize, Id, Kind, Point, Project};
use std::collections::BTreeSet;

mod frame;
mod interaction;
mod signals;
pub use signals::{HoverHit, HoverIndex, SignalHover};

/// Optional transaction observer for frontend caches. No callbacks for drag previews.
pub trait ProjectObserver: Default {
    fn advance(&mut self, before: &Project, after: &Project);
}
impl ProjectObserver for () {
    fn advance(&mut self, _: &Project, _: &Project) {}
}

pub const CLIPBOARD_MARKER: &str = "Slew selection (paste into the same window)";

pub fn supported_gate_size(gate: Gate, size: GateSize) -> GateSize {
    match (gate, size) {
        (Gate::Buffer, _) | (Gate::Not, GateSize::Medium) => GateSize::Narrow,
        _ => size,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Wire,
    Poke,
    Place(Kind),
}
enum Gesture {
    PlaceAnnotation {
        start: Point,
    },
    ResizeAnnotation {
        id: Id,
        handle: frame::Handle,
        before: Snapshot,
    },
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
        start: PointF,
        current: PointF,
        previous: BTreeSet<Id>,
        additive: bool,
    },
    Wire {
        start: Point,
        end: Point,
    },
    Endpoint {
        end: Point,
        before: Snapshot,
        fixed: Point,
        id: Id,
        flip: bool,
    },
}

/// Identifies an open component draft across instance navigation and template changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DraftTarget {
    root: Id,
    circuit: Id,
    pub path: Vec<Id>,
    pub placing: bool,
    id: Id,
}
impl DraftTarget {
    pub fn capture(
        editor: &Editor<impl ProjectObserver>,
        (placing, id): (bool, Id),
    ) -> Option<(Self, &Component)> {
        let component = if placing {
            &editor.template
        } else {
            editor.session.circuit.component(id)?
        };
        if component.id != id {
            return None;
        }
        let context = &editor.session.context;
        Some((
            Self {
                root: context.root,
                circuit: context.active,
                path: context.path.clone(),
                placing,
                id,
            },
            component,
        ))
    }
    pub fn commit(&self, editor: &mut Editor<impl ProjectObserver>, component: Component) {
        if self.placing {
            editor.template = component;
        } else {
            editor.update_property(component);
            editor.commit_properties();
        }
    }
}

pub struct Editor<O: ProjectObserver = ()> {
    pub session: EditSession,
    history: History,
    pub open_instance: Option<Id>,
    pub analyze_circuit: Option<Id>,
    pub context_instance: Option<Id>,
    pub project_error: Option<String>,
    pub tool: Tool,
    pub base_visibility: BaseVisibility,
    pub auto_wire: bool,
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
    pub simulation: SimulationControls,
    clipboard: Option<Circuit>,
    publish_clipboard: bool,
    paste_count: i32,
    gesture: Option<Gesture>,
    pub(crate) annotation_badges: std::cell::RefCell<frame::AnnotationBadges>,
    wire_start: Option<Point>,
    pub observer: O,
}
impl<O: ProjectObserver> Default for Editor<O> {
    fn default() -> Self {
        Self::new(Project::default(), crate::Settings::default())
    }
}
impl<O: ProjectObserver> Editor<O> {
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
            base_visibility: BaseVisibility::default(),
            auto_wire: settings.auto_wire,
            template: Component::new(Kind::Gate(Gate::And), Point::ZERO),
            memory_target: None,
            pla_target: None,
            focus_text: false,
            simulation: SimulationControls::new(settings.tick_hz),
            clipboard: None,
            publish_clipboard: false,
            paste_count: 0,
            gesture: None,
            annotation_badges: Default::default(),
            wire_start: None,
            observer: O::default(),
        }
    }
    pub fn fit(&self, camera: &mut crate::Camera, size: Vec2F) {
        let appearance = self.session.context.appearance_mode;
        let rect = if appearance {
            let (a, b) = crate::appearance::AppearanceEditor::current(self).bounds();
            RectF::from_points(bounds::pos(a), bounds::pos(b)).expand(20.)
        } else {
            self.schematic_bounds(|_| true)
        };
        camera.fit(size, rect, appearance);
    }
    fn schematic_bounds(&self, include: impl Fn(Id) -> bool) -> RectF {
        let mut rect = RectF::EMPTY;
        for component in &self.session.circuit.components {
            if self.base_visibility.shows(component.kind) && include(component.id) {
                rect = rect.union(bounds::bounds(component));
                if matches!(component.kind, Kind::Frame | Kind::Callout)
                    && let Some((a, b)) = component.label_bounds()
                {
                    rect = rect.union(RectF::from_points(bounds::pos(a), bounds::pos(b)));
                }
            }
        }
        for w in &self.session.circuit.wires {
            if include(w.id) {
                rect.extend_with(bounds::pos(w.a));
                rect.extend_with(bounds::pos(w.b));
            }
        }
        rect
    }
    pub fn bounds_for(&self, ids: &BTreeSet<Id>) -> Option<RectF> {
        let rect = self.schematic_bounds(|id| ids.contains(&id));
        rect.is_finite().then_some(rect)
    }
    pub fn selection_bounds(&self) -> Option<RectF> {
        self.bounds_for(&self.session.selection)
    }
    pub fn snapshot(&self) -> Snapshot {
        self.session.snapshot()
    }
    fn restore(&mut self, state: Snapshot) {
        self.observer.advance(&self.session.project, &state.project);
        self.session.restore(state);
        self.deselect_hidden();
        self.sync_project();
        self.revalidate_placement();
    }
    fn revalidate_placement(&mut self) {
        let valid = match self.template.kind {
            Kind::Subcircuit(id) => self
                .session
                .project
                .can_instantiate(self.session.context.active, id),
            Kind::Plugin => self
                .template
                .plugin
                .as_ref()
                .is_some_and(|p| self.has_plugin(p)),
            _ => true,
        };
        if !valid {
            if matches!(self.tool, Tool::Place(_)) {
                self.tool = Tool::Select;
            }
            self.template = self.fresh_template(Kind::Gate(Gate::And));
            self.template_chosen = false;
        }
    }
    fn has_plugin(&self, plugin: &slew_core::plugin::api::Component) -> bool {
        let project = &self.session.project;
        project
            .plugin_sources
            .iter()
            .any(|s| s.plugin == plugin.plugin && s.version == plugin.version)
            || project
                .circuits
                .iter()
                .flat_map(|d| &d.circuit.components)
                .filter_map(|c| c.plugin.as_ref())
                .any(|p| p.plugin == plugin.plugin && p.version == plugin.version)
    }
    /// Library snapshots are already validated. Normalizing wires here would
    /// change the source geometry and could split or merge parent wires.
    pub(crate) fn commit_library(&mut self, project: Project) {
        if project == self.session.project {
            return;
        }
        let before = self.snapshot();
        let context = &mut self.session.context;
        let resolved = context.path.iter().try_fold(context.root, |id, item| {
            match project.circuit(id)?.circuit.component(*item)?.kind {
                Kind::Subcircuit(child) => Some(child),
                _ => None,
            }
        });
        let removed = project.circuit(context.active).is_none();
        if removed {
            context.active = project.main;
        }
        if removed || resolved != Some(context.active) {
            context.root = context.active;
            context.path.clear();
            context.appearance_mode = false;
        }
        if context.active != before.context.active
            || project.circuit(context.active) != before.project.circuit(context.active)
        {
            self.session.selection.clear();
        }
        self.observer.advance(&before.project, &project);
        self.session.replace_project(project);
        self.sync_project();
        self.revalidate_placement();
        self.history.record(before, &self.session);
    }

    pub fn record(&mut self, before: Snapshot) {
        self.sync_project();
        self.session.normalize_wires_since(&before);
        self.observer
            .advance(&before.project, &self.session.project);
        let original = before.checkpoint;
        self.session.changed();
        if !self.history.record(before, &self.session) {
            // A grouped property edit may have returned to its original value.
            self.session.checkpoint = original;
        }
    }
    pub fn sync_after_frame(&mut self) {
        // The working circuit previews connected geometry. Only release publishes it via
        // record(), so simulation, autosave and history all see the same completed edit.
        if !matches!(
            self.gesture,
            Some(
                Gesture::Move { .. } | Gesture::ResizeAnnotation { .. } | Gesture::Endpoint { .. }
            )
        ) {
            self.sync_project();
        }
    }

    pub fn set_main_circuit(&mut self, id: Id) {
        if self
            .session
            .project
            .circuit(id)
            .is_some_and(|d| d.is_read_only())
        {
            self.project_error = Some(crate::libraries::READ_ONLY.into());
            return;
        }
        if self.session.project.main != id && self.session.project.circuit(id).is_some() {
            let before = self.snapshot();
            self.session.project.main = id;
            // Only project metadata changed. The active working copy needs no wire normalization.
            self.session.changed();
            self.history.record(before, &self.session);
        }
    }
    pub fn commit_properties(&mut self) {
        if let Some(before) = self.history.take_properties() {
            self.record(before);
        }
    }
    pub fn update_circuit_label(&mut self, label: slew_core::CircuitLabel) {
        if !self.allow_edit() {
            return;
        }
        if self.session.circuit.label == label {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session.circuit.label = label;
    }
    pub fn update_appearance(&mut self, appearance: slew_core::Appearance) {
        if !self.allow_edit() {
            return;
        }
        if self.session.circuit.appearance.as_ref() == Some(&appearance) {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session.circuit.appearance = Some(appearance);
    }
    pub fn update_property(&mut self, component: Component) {
        if !self.allow_edit() {
            return;
        }
        if self.session.circuit.component(component.id) == Some(&component) {
            return;
        }
        self.history.begin_properties(&self.session);
        self.session
            .circuit
            .replace_component_options(component, self.auto_wire, |_| {});
    }
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }
    pub fn can_paste(&self) -> bool {
        !self.is_read_only()
            && self
                .clipboard
                .as_ref()
                .is_some_and(|c| self.allowed_components(c).is_ok())
    }
    fn allowed_components(&self, circuit: &Circuit) -> Result<(), &'static str> {
        let mut checked = BTreeSet::new();
        for c in &circuit.components {
            if let Kind::Subcircuit(id) = c.kind
                && !self
                    .session
                    .project
                    .can_instantiate(self.session.context.active, id)
            {
                return Err("Pasting would create a missing or recursive subcircuit.");
            }
            if let Some(p) = &c.plugin
                && checked.insert((&p.plugin, &p.version))
                && !self.has_plugin(p)
            {
                return Err("Add the plugin to this project before placing its components.");
            }
        }
        Ok(())
    }
    pub fn can_rotate(&self) -> bool {
        if self.is_read_only() {
            return false;
        }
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
    /// Release momentary input even when a modal intercepts the pointer release.
    pub fn window_input(&mut self, active: bool, primary_down: bool) {
        if !active {
            self.cancel_slider();
            self.simulation.release_keyboard();
        }
        if !active || self.session.context.appearance_mode || !primary_down {
            self.simulation.release_momentary();
        }
    }
    fn cancel_slider(&mut self) {
        if matches!(self.gesture, Some(Gesture::Slider { .. })) {
            self.cancel_gesture();
        }
    }
    pub fn cancel_gesture(&mut self) {
        match self.gesture.take() {
            Some(Gesture::ResizeAnnotation { before, .. }) => {
                // Resizing only previews geometry. Cancelling it must leave the
                // published revision and the running simulation untouched.
                *self.session.circuit = before.circuit().clone();
                self.session.selection = before.selection;
            }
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
        let remember = settings.remember_last_properties;
        let old = std::mem::replace(self, Self::new(project, settings));
        if remember {
            self.remembered_templates = Some(old.remembered_templates.unwrap_or_default());
            self.remember_template(old.template, old.template_chosen);
        }
    }

    /// Inactive built-in templates, or None when template memory is disabled.
    pub fn remembered_templates(&self) -> Option<&[Component]> {
        self.remembered_templates.as_deref()
    }

    fn placement_template(&mut self, kind: Kind) -> Component {
        if let Some(index) = self
            .remembered_templates()
            .and_then(|templates| templates.iter().position(|template| template.kind == kind))
            && let Some(memory) = &mut self.remembered_templates
        {
            return memory.swap_remove(index);
        }
        self.fresh_template(kind)
    }

    /// Preview a tool without disturbing the current tool, selection or template memory.
    pub fn placement_preview(&self, kind: Kind) -> Component {
        if self.template_chosen && self.template.kind == kind {
            return self.template.clone();
        }
        self.remembered_templates()
            .and_then(|values| values.iter().find(|c| c.kind == kind))
            .cloned()
            .unwrap_or_else(|| self.fresh_template(kind))
    }

    fn fresh_template(&self, kind: Kind) -> Component {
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
            let defaults = &self.placement_defaults;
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

    pub fn set_plugin_tool(&mut self, plugin: slew_core::plugin::api::Component) {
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
        if !self.allow_edit() {
            return;
        }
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
        self.deselect_hidden();
        self.tool = Tool::Select;
    }
    fn deselect_hidden(&mut self) {
        if self.base_visibility != BaseVisibility::default() {
            for c in &self.session.circuit.components {
                if !self.base_visibility.shows(c.kind) {
                    self.session.selection.remove(&c.id);
                    if let Some(Gesture::Box { previous, .. }) = &mut self.gesture {
                        previous.remove(&c.id);
                    }
                }
            }
        }
    }
    pub fn set_base_visibility(&mut self, kind: Kind, visible: bool) {
        if !BaseVisibility::is_base(kind) {
            return;
        }
        self.base_visibility.set(kind, visible);
        if !visible {
            if let Some(Gesture::ResizeAnnotation { id, .. }) = self.gesture
                && self
                    .session
                    .circuit
                    .component(id)
                    .is_some_and(|c| c.kind == kind)
            {
                self.cancel_gesture();
            }
            self.deselect_hidden();
        }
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
        if !self.allow_edit() {
            return;
        }
        self.copy();
        self.delete();
    }
    fn paste_circuit(&mut self, clip: Circuit, offset: Point) {
        if let Err(error) = self.allowed_components(&clip) {
            self.project_error = Some(error.into());
            return;
        }
        self.cancel_gesture();
        self.commit_properties();
        let before = self.snapshot();
        self.session.selection.clear();
        for mut c in clip.components {
            c.position = c.position + offset;
            if c.kind == Kind::Frame {
                c.position = c.frame.clamp_position(c.position);
            } else if c.kind == Kind::Callout {
                c.position = c.callout.clamp_position(c.position);
            }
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
        if !self.allow_edit() {
            return;
        }
        if let Some(clip) = self.clipboard.clone() {
            self.paste_count += 1;
            self.paste_circuit(
                clip,
                Point::new(self.paste_count * GRID, self.paste_count * GRID),
            );
        }
    }
    pub fn duplicate(&mut self) {
        if !self.allow_edit() {
            return;
        }
        if !self.session.selection.is_empty() {
            self.paste_circuit(self.selected_copy(), Point::new(GRID, GRID));
        }
    }
    pub fn rotate(&mut self) {
        if !self.allow_edit() {
            return;
        }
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
            self.session
                .circuit
                .replace_component_options(c, self.auto_wire, |_| {});
        }
        self.record(before);
    }
    pub fn nudge(&mut self, delta: Point) {
        if !self.allow_edit() {
            return;
        }
        self.commit_properties();
        let before = self.snapshot();
        self.session.circuit.move_selection_options(
            &self.session.selection,
            delta,
            self.auto_wire,
            |_| {},
        );
        self.record(before);
    }
    pub fn place(&mut self, at: Point) {
        if !self.allow_edit() {
            return;
        }
        if let Some(p) = &self.template.plugin
            && !self.has_plugin(p)
        {
            self.project_error =
                Some("Add the plugin to this project before placing its components.".into());
            self.revalidate_placement();
            return;
        }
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
        let c = self.placement_at(at);
        self.base_visibility.set(c.kind, true);
        self.focus_text = c.kind == Kind::Text;
        self.session.selection = BTreeSet::from([self.session.circuit.add_component(c)]);
        self.tool = Tool::Select;
        self.record(before);
    }
    fn add_route(&mut self, a: Point, b: Point, flip: bool) {
        if !self.allow_edit() {
            return;
        }
        let horizontal = interaction::preferred_route_horizontal(&self.session.circuit, a, b, flip);
        let before = self.snapshot();
        self.session.selection = self
            .session
            .circuit
            .add_route(a, b, horizontal)
            .into_iter()
            .collect();
        self.record(before);
    }
    pub fn take_clipboard(&mut self) -> Option<&'static str> {
        std::mem::take(&mut self.publish_clipboard).then_some(CLIPBOARD_MARKER)
    }
}

#[cfg(test)]
mod tests;
