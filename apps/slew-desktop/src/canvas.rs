//! Live schematic recording and the ordered inputs to Rune's canvas effect.
use crate::State;
use slew_core::Id;
use slew_editor::{
    PointF, RectF,
    i18n::with_language,
    scene::{CanvasSink, DrawOp, RenderPolicy, TextMetrics, TextOp},
};
use slew_render::{
    SceneSink,
    gpu_batch::LivePlan,
    raster::Bitmap,
    tile::{Bodies, Stamp, Wires},
};
use std::{cell::RefCell, rc::Rc};

/// The foreground model version includes the document, selection, tool,
/// appearance gestures and display settings. Pointer samples and the camera
/// can change without borrowing the model. Hover hints live in the UI tree.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct CanvasKey {
    generation: u64,
    model: u64,
    circuit: (Id, u64),
    appearance: bool,
    snapshot: u64,
    slot: [f32; 4],
    scale: f32,
    zoom: f32,
    offset: slew_editor::Vec2F,
    pointer: Option<PointF>,
    modifiers: slew_editor::Modifiers,
    down: bool,
    panning: bool,
    captured: bool,
}
impl CanvasKey {
    #[cfg(test)]
    pub fn changes(self, next: Self) -> Vec<&'static str> {
        let mut changes = Vec::new();
        macro_rules! compare {
            ($($field:ident),*) => {
                $(if self.$field != next.$field { changes.push(stringify!($field)); })*
            };
        }
        compare!(
            generation, model, circuit, appearance, snapshot, slot, scale, zoom, offset, pointer,
            modifiers, down, panning, captured
        );
        changes
    }

    pub fn stationary(self, next: Self) -> bool {
        !next.appearance
            && Self {
                snapshot: next.snapshot,
                ..self
            } == next
    }
    pub fn new(s: &State, scale: f32, slot: [f32; 4]) -> Self {
        let input = s.pointer.sample(s.view.camera, s.view.rect);
        Self {
            generation: s.generation,
            model: s.m.version,
            circuit: (
                s.m.editor.session.context.active,
                s.m.editor.session.circuit_revision(),
            ),
            appearance: s.art(),
            snapshot: s.revision,
            slot,
            scale,
            zoom: input.camera.zoom,
            offset: input.camera.offset,
            pointer: input.pointer,
            modifiers: input.modifiers,
            down: input.down,
            panning: input.panning,
            captured: s.pointer.captured(),
        }
    }
}

// Rune may skip the effect on a partial frame. Include both collection
// order and bitmap identity when comparing retained ink and live operations.
#[derive(PartialEq)]
pub struct Picture {
    generation: u64,
    revision: u64,
    pub scale: f32,
    pub slot: [f32; 4],
    pub ops: Vec<DrawOp>,
    pub stamps: Vec<Stamp<Rc<Bitmap>>>,
    pub compact: bool,
}

/// Both the live preview and the exported PNG exclude active tool overlays.
pub fn record_preview(
    scene: &SceneSink,
    model: &slew_app::WorkspaceState,
    preview: &slew_app::dialogs::ExportPreview,
) {
    let mut settings = model.display_settings();
    settings.show_grid = preview.grid;
    with_language(settings.language, || {
        if model.editor.session.context.appearance_mode {
            let input = slew_editor::input::CanvasInput {
                camera: preview.camera,
                rect: preview.rect.get(),
                blocked: true,
                ..Default::default()
            };
            scene.appearance(&model.editor, &model.appearance, &settings, &input);
        } else {
            scene.circuit(&model.editor, &settings, preview.viewport(), None);
        }
    });
}

pub struct LiveScene {
    pub scene: SceneSink,
    capture: RefCell<Option<LivePlan>>,
    bodies: RefCell<Bodies<Rc<Bitmap>>>,
    wires: RefCell<Wires<Rc<Bitmap>>>,
}

impl LiveScene {
    pub fn new(scale: f32, fonts: slew_render::text::Fonts) -> Self {
        Self {
            scene: SceneSink::with_fonts(scale, fonts),
            capture: RefCell::default(),
            bodies: RefCell::default(),
            wires: RefCell::default(),
        }
    }

    pub fn clear_project_caches(&mut self) {
        self.scene.clear_project_caches();
        self.bodies.take();
        self.wires.take();
    }

    pub fn refresh(&self, plan: &mut LivePlan, s: &State) -> bool {
        with_language(s.m.settings.language, || {
            plan.refresh(&self.scene, &s.view, &s.m.editor)
        })
    }

    pub fn record(
        &mut self,
        s: &State,
        scale: f32,
        slot: [f32; 4],
        retain: bool,
    ) -> (Picture, Option<LivePlan>) {
        self.scene.set_scale(scale);
        let settings = s.m.display_settings();
        let editor = &s.m.editor;
        let input = s.pointer.sample(s.view.camera, s.view.rect);
        let policy = RenderPolicy::matched(&settings, scale);
        let compact_scale = policy.detail.compact_scale(s.view.camera.zoom);
        self.bodies.get_mut().enable_retention(!s.art());
        with_language(settings.language, || {
            if s.art() {
                self.scene.appearance_with_policy(
                    editor,
                    &s.m.appearance,
                    &settings,
                    &input,
                    policy,
                );
            } else {
                self.bodies.get_mut().prepare_bodies(
                    &self.scene,
                    self.wires.get_mut(),
                    editor,
                    &settings,
                    s.view,
                    policy.detail,
                );
                if retain {
                    self.capture.replace(LivePlan::new(
                        &editor.simulation.view,
                        s.view.rect,
                        compact_scale,
                        self.scene.theme(&settings),
                    ));
                }
                self.scene
                    .circuit_into(self, editor, &settings, s.view, Some(&input), policy);
            }
        });
        (
            Picture {
                generation: s.generation,
                revision: s.revision,
                scale,
                slot,
                ops: self.scene.take(),
                stamps: std::mem::take(&mut self.bodies.get_mut().order),
                compact: compact_scale.is_some(),
            },
            self.capture.take(),
        )
    }

    pub fn recycle(&mut self, mut picture: Picture) {
        self.scene.recycle(picture.ops);
        picture.stamps.clear();
        self.bodies.get_mut().order = picture.stamps;
    }
}

impl CanvasSink for LiveScene {
    fn hidden_text(&self, em: f32) {
        self.bodies.borrow_mut().hidden_text(em);
    }
    fn begin_geometry(&self, generation: u64) {
        self.bodies
            .borrow_mut()
            .geometry(&mut self.wires.borrow_mut(), generation);
    }
    fn reuse_body(&self, id: Id, position: PointF) -> Option<RectF> {
        self.bodies.borrow_mut().try_body(&self.scene, id, position)
    }
    fn finish_body(&self, id: Id, position: PointF) {
        self.bodies
            .borrow_mut()
            .record_body(&self.scene, id, position, |map| {
                Rc::new(Bitmap::from_pixmap(map))
            });
    }
    fn begin_live(&self, ink: slew_editor::scene::LiveInk) {
        if let Some(plan) = self.capture.borrow_mut().as_mut() {
            plan.begin(&self.scene, ink);
        }
    }
    fn end_live(&self) {
        if let Some(plan) = self.capture.borrow_mut().as_mut() {
            plan.end(&self.scene);
        }
    }
    fn emit(&self, op: DrawOp) {
        self.scene.emit(op)
    }
    fn measure(&self, text: &TextOp) -> TextMetrics {
        self.scene.measure(text)
    }
}
