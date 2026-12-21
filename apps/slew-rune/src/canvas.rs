//! Live schematic recording and the ordered inputs to Rune's canvas effect.
use crate::State;
use slew_core::Id;
use slew_editor::{
    PointF, RectF,
    i18n::with_language,
    scene::{CanvasSink, DrawOp, TextMetrics, TextOp},
};
use slew_render::{
    SceneSink,
    raster::Bitmap,
    tile::{Bodies, Stamp, Wires},
};
use std::{cell::RefCell, rc::Rc};

/// The foreground model version includes the document, selection, tool,
/// appearance gestures and display settings. Pointer samples and the camera
/// can change without borrowing the model. Hover hints live in the UI tree.
#[derive(Clone, Copy, PartialEq)]
pub struct CanvasKey {
    generation: u64,
    model: u64,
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
    pub fn new(s: &State, scale: f32, slot: [f32; 4]) -> Self {
        let input = s.pointer.sample(s.view.camera, s.view.rect);
        Self {
            generation: s.generation,
            model: s.m.version,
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
    bodies: RefCell<Bodies<Rc<Bitmap>>>,
    wires: RefCell<Wires<Rc<Bitmap>>>,
}

impl LiveScene {
    pub fn new(scale: f32, fonts: slew_render::text::Fonts) -> Self {
        Self {
            scene: SceneSink::with_fonts(scale, fonts),
            bodies: RefCell::default(),
            wires: RefCell::default(),
        }
    }

    pub fn clear_project_caches(&mut self) {
        self.scene.clear_project_caches();
        self.bodies.take();
        self.wires.take();
    }

    pub fn record(&mut self, s: &State, scale: f32, slot: [f32; 4]) -> Picture {
        self.scene.set_scale(scale);
        let settings = s.m.display_settings();
        let editor = &s.m.editor;
        let input = s.pointer.sample(s.view.camera, s.view.rect);
        self.bodies.get_mut().enable_retention(!s.art());
        with_language(settings.language, || {
            if s.art() {
                self.scene
                    .appearance(editor, &s.m.appearance, &settings, &input);
            } else {
                self.bodies.get_mut().prepare_bodies(
                    &self.scene,
                    self.wires.get_mut(),
                    editor,
                    &settings,
                    s.view,
                );
                self.scene
                    .circuit_into(self, editor, &settings, s.view, Some(&input));
            }
        });
        Picture {
            generation: s.generation,
            revision: s.revision,
            scale,
            slot,
            ops: self.scene.take(),
            stamps: std::mem::take(&mut self.bodies.get_mut().order),
            compact: self.compact(),
        }
    }

    pub fn recycle(&mut self, mut picture: Picture) {
        self.scene.recycle(picture.ops);
        picture.stamps.clear();
        self.bodies.get_mut().order = picture.stamps;
    }
}

impl CanvasSink for LiveScene {
    fn compact(&self) -> bool {
        self.bodies.borrow().low_zoom()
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
    fn emit(&self, op: DrawOp) {
        self.scene.emit(op)
    }
    fn measure(&self, text: &TextOp) -> TextMetrics {
        self.scene.measure(text)
    }
}
