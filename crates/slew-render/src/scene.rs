//! Per-canvas display list, editor geometry and shared CPU replay resources.
use crate::{
    paint::{self, Target},
    raster::{RasterCache, budget},
    text::{Fonts, Ink, RasterMode, TextSystem},
};
use slew_editor::{
    Editor, RectF, ResolvedTheme, Settings,
    appearance::AppearanceEditor,
    drawing::{self, CanvasCursor, CircuitCache, Painter, Viewport},
    editor::{HoverIndex, ProjectObserver},
    input::CanvasInput,
    scene::{CanvasSink, DrawOp, RenderPolicy, TextMetrics, TextOp},
};
use std::{
    cell::{Cell, Ref, RefCell, RefMut},
    rc::Rc,
};

/// Records policy-resolved editor scenes. Live backends can wrap this sink to
/// retain tiles independently of the display list used for CPU export.
pub struct SceneSink {
    scale: Cell<f32>,
    theme: RefCell<Option<(Settings, ResolvedTheme)>>,
    text: RefCell<TextSystem>,
    rasters: RefCell<RasterCache>,
    pub(crate) ops: RefCell<Vec<DrawOp>>,
    pub(crate) cache: RefCell<CircuitCache>,
    hover: RefCell<HoverIndex>,
}

impl SceneSink {
    pub fn new(scale: f32) -> Self {
        Self::with_fonts(scale, Fonts::default())
    }

    pub fn with_fonts(scale: f32, fonts: Fonts) -> Self {
        assert!(scale > 0. && scale.is_finite());
        Self {
            scale: Cell::new(scale),
            theme: RefCell::default(),
            text: RefCell::new(TextSystem::new(fonts)),
            rasters: RefCell::default(),
            ops: RefCell::default(),
            cache: RefCell::default(),
            hover: RefCell::default(),
        }
    }

    /// Keep label geometry even when a magnified screenshot needs a smaller
    /// raster to stay within glyph and mask limits.
    pub fn for_screenshot(scale: f32, fonts: Fonts) -> Self {
        let mut sink = Self::with_fonts(scale, fonts);
        sink.text.get_mut().scale_large_labels = true;
        sink
    }

    pub(crate) fn validate_label(&self, op: &TextOp) -> Result<f32, &'static str> {
        self.text.borrow().validate(op, self.scale())
    }

    pub fn reset_scene(&self) {
        self.rasters.take();
        self.cache.take();
        self.hover.take();
        self.ops.take();
    }

    pub fn clear_circuit_caches(&self) {
        self.reset_scene();
        self.text.borrow_mut().clear_circuit_caches();
    }

    pub fn clear_project_caches(&self) {
        self.reset_scene();
        self.text.borrow_mut().clear_project_caches();
        self.theme.take();
    }

    pub fn hover(&self) -> RefMut<'_, HoverIndex> {
        self.hover.borrow_mut()
    }

    /// Measured component bounds for the current circuit in document order.
    pub fn visual_bounds(&self) -> Ref<'_, [Option<RectF>]> {
        Ref::map(self.cache.borrow(), CircuitCache::visual_bounds)
    }

    /// Measure the same unclipped ink as replay without allocating raster
    /// tiles. Collect the families actually chosen by shaping, including fallback.
    pub fn measure_with_fonts(
        &self,
        op: &TextOp,
        families: &mut std::collections::BTreeSet<String>,
    ) -> Result<TextMetrics, &'static str> {
        self.text
            .borrow_mut()
            .measure_with_fonts(op, self.scale(), families)
    }

    /// Rasterize a document label with this canvas's font inventory and scale.
    pub fn label(&self, op: &TextOp, mode: RasterMode) -> Result<Rc<Ink>, &'static str> {
        self.text.borrow_mut().label(op, self.scale(), mode)
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub fn set_scale(&self, scale: f32) {
        assert!(scale > 0. && scale.is_finite());
        self.scale.set(scale);
    }

    pub fn recycle(&self, mut ops: Vec<DrawOp>) {
        ops.clear();
        if ops.capacity() * size_of::<DrawOp>() <= budget::SCENE {
            self.ops.replace(ops);
        }
    }

    pub fn take(&self) -> Vec<DrawOp> {
        self.ops.take()
    }

    // The same sink paints many catalogue symbols and successive live frames.
    pub fn theme(&self, settings: &Settings) -> ResolvedTheme {
        if let Some((key, theme)) = self.theme.borrow().as_ref()
            && key == settings
        {
            return *theme;
        }
        let theme = ResolvedTheme::from(settings);
        self.theme.replace(Some((settings.clone(), theme)));
        theme
    }

    pub fn painter(&self, rect: RectF, settings: &Settings) -> Painter<'_> {
        Painter::new(self, rect, self.scale(), self.theme(settings))
    }

    /// Append the complete circuit. Omitting input suppresses editing overlays.
    pub fn circuit(
        &self,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
        input: Option<&CanvasInput>,
    ) -> Option<CanvasCursor> {
        self.circuit_into(
            self,
            editor,
            settings,
            viewport,
            input,
            RenderPolicy::full(settings),
        )
    }

    /// A live adapter can intercept body and geometry hooks before forwarding
    /// emitted operations and measurements to this scene.
    pub fn circuit_into(
        &self,
        sink: &dyn CanvasSink,
        editor: &Editor<impl ProjectObserver>,
        settings: &Settings,
        viewport: Viewport,
        input: Option<&CanvasInput>,
        policy: RenderPolicy,
    ) -> Option<CanvasCursor> {
        let p = Painter::new(sink, viewport.rect, self.scale(), self.theme(settings))
            .with_policy(policy, viewport.camera.zoom);
        drawing::background(&p, &viewport, policy.show_grid, policy.show_origin);
        drawing::editor_circuit(&p, &viewport, editor, &mut self.cache.borrow_mut());
        input.and_then(|i| {
            if i.down || i.dragging {
                // In-progress geometry has not been published to the document.
                drawing::overlays(&p, editor, i)
            } else {
                drawing::overlays_indexed(&p, editor, i, &mut self.hover.borrow_mut())
            }
        })
    }

    pub fn appearance(
        &self,
        editor: &Editor<impl ProjectObserver>,
        appearance: &AppearanceEditor,
        settings: &Settings,
        input: &CanvasInput,
    ) {
        self.appearance_with_policy(
            editor,
            appearance,
            settings,
            input,
            RenderPolicy::full(settings),
        );
    }

    pub fn appearance_with_policy(
        &self,
        editor: &Editor<impl ProjectObserver>,
        appearance: &AppearanceEditor,
        settings: &Settings,
        input: &CanvasInput,
        policy: RenderPolicy,
    ) {
        let viewport = Viewport {
            rect: input.rect,
            camera: input.camera,
        };
        let p = self
            .painter(viewport.rect, settings)
            .with_policy(policy, viewport.camera.zoom);
        drawing::background(&p, &viewport, policy.show_grid, policy.show_origin);
        let world = input
            .pointer
            .filter(|_| input.hovered && !input.blocked)
            .map(|p| input.world(p));
        drawing::appearance(
            &p,
            &viewport,
            editor,
            appearance,
            &appearance.preview(editor),
            world,
        );
    }

    pub fn replay(
        &self,
        out: &mut impl Target,
        scene: &[DrawOp],
        rect: RectF,
        scale: f32,
    ) -> Result<(), &'static str> {
        paint::replay(
            out,
            scene,
            rect,
            scale,
            &mut self.text.borrow_mut(),
            &mut self.rasters.borrow_mut(),
        )
    }
}

impl CanvasSink for SceneSink {
    fn emit(&self, op: DrawOp) {
        self.ops.borrow_mut().push(op)
    }
    fn measure(&self, op: &TextOp) -> TextMetrics {
        self.text.borrow_mut().measure(op, self.scale())
    }
}
