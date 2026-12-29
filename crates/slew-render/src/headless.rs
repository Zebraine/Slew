//! Display-free project export using the same scene and CPU target as the desktop.
use crate::{SceneSink, cpu, text::Fonts};
use slew_core::{Id, Project};
use slew_editor::{
    Camera, ColorScheme, Editor, Language, PointF, RectF, Settings, SimulationView, ThemeMode,
    Vec2F,
    appearance::AppearanceEditor,
    bounds,
    drawing::{self, CircuitCache, Viewport},
    i18n,
};

mod overlay;
mod visuals;
pub use overlay::{Overlay, OverlayStyle, overlay_bounds};
pub use visuals::{TextOverlap, VisualInspection, WireTextCollision};

#[derive(Clone, Debug)]
pub struct RenderOptions {
    pub circuit: Option<Id>,
    pub appearance: bool,
    pub theme: ThemeMode,
    pub scheme: ColorScheme,
    pub language: Language,
    /// Physical pixels per logical point.
    pub scale: f32,
    /// Camera magnification. Without a fixed frame, fit any supplied pixel dimensions.
    pub zoom: Option<f32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// World units around measured content. Ignored for an explicit viewport.
    pub padding: f32,
    pub show_grid: bool,
    /// Show live wire and pin values, leaving instrument displays intact.
    pub show_values: bool,
    /// Inspect all circuit text at unit zoom, excluding overlays.
    pub inspect_visuals: bool,
    /// Logical crop after camera zoom. Pixel dimensions can override its size.
    pub viewport: Option<RectF>,
    /// Crop before zoom and padding, instead of measuring the entire document.
    pub world_bounds: Option<RectF>,
    /// World-space annotations, in paint order.
    pub overlays: Vec<Overlay>,
    /// Viewport legend, independent of annotation counts and document bounds.
    pub overlay_badge: Option<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            circuit: None,
            appearance: false,
            theme: ThemeMode::Light,
            scheme: ColorScheme::Default,
            language: Language::English,
            scale: 1.,
            zoom: None,
            width: None,
            height: None,
            padding: 40.,
            show_grid: true,
            show_values: true,
            inspect_visuals: false,
            viewport: None,
            world_bounds: None,
            overlays: Vec::new(),
            overlay_badge: None,
        }
    }
}

#[derive(Debug)]
pub struct RenderedImage {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Logical crop in zoomed document coordinates.
    pub viewport: RectF,
    /// Outer pixel edges mapped back through the camera into world coordinates.
    pub world_viewport: RectF,
    /// One flag per overlay, in paint order, including the stroke but excluding its caption.
    pub visible_overlays: Vec<bool>,
    /// Measured badge boxes not fully contained in the final image.
    pub clipped_captions: usize,
    pub visual_inspection: Option<VisualInspection>,
    pub circuit_id: Id,
    pub circuit_name: String,
}

fn valid(rect: RectF) -> bool {
    rect.is_finite() && rect.size().is_finite() && rect.width() > 0. && rect.height() > 0.
}

impl RenderOptions {
    fn frame(&self, bounds: RectF) -> Result<(Viewport, u32, u32), String> {
        let scale = self.scale;
        let zoom = self
            .zoom
            .unwrap_or_else(|| match (self.viewport, self.width, self.height) {
                (Some(_), ..) | (_, None, None) => 1.,
                (_, w, h) => {
                    (w.map_or(f32::INFINITY, |v| v as f32 / bounds.width()))
                        .min(h.map_or(f32::INFINITY, |v| v as f32 / bounds.height()))
                        / scale
                }
            });
        let size = self
            .viewport
            .map_or_else(|| bounds.size() * zoom, |v| v.size());
        let w = self.width.unwrap_or_else(|| (size.x * scale).ceil() as u32);
        let h = self
            .height
            .unwrap_or_else(|| (size.y * scale).ceil() as u32);
        if !cpu::supported(w, h) {
            return Err(format!(
                "Invalid PNG dimensions {w} x {h} (limit {} pixels, 32768 per side)",
                cpu::MAX_PIXELS
            ));
        }
        let rect = if let Some(v) = self.viewport {
            RectF::from_min_size(
                v.min,
                Vec2F::new(
                    self.width.map_or(v.width(), |_| w as f32 / scale),
                    self.height.map_or(v.height(), |_| h as f32 / scale),
                ),
            )
        } else {
            RectF::from_center_size(
                (bounds.center().to_vec() * zoom).to_point(),
                Vec2F::new(w as f32, h as f32) / scale,
            )
        };
        if !valid(rect) || !(rect.size() / zoom).is_finite() || !(bounds.size() * zoom).is_finite()
        {
            return Err("Invalid render viewport or zoom".into());
        }
        Ok((
            Viewport {
                rect,
                camera: Camera {
                    zoom,
                    offset: -rect.min.to_vec(),
                },
            },
            w,
            h,
        ))
    }
}

/// Render a circuit definition, optionally using an instance's read-only snapshot.
/// No selection, pointer or editing overlays are included.
pub fn render_project_png(
    project: &Project,
    simulation: Option<&SimulationView>,
    options: &RenderOptions,
) -> Result<RenderedImage, String> {
    render_project_png_with_fonts(project, simulation, options, Fonts::default())
}

/// Reuse a caller's font inventory for document ink and diagnostic annotations.
pub fn render_project_png_with_fonts(
    project: &Project,
    simulation: Option<&SimulationView>,
    options: &RenderOptions,
    fonts: Fonts,
) -> Result<RenderedImage, String> {
    if options.appearance && options.inspect_visuals {
        return Err("Visual inspection requires a circuit view".into());
    }
    if let Some(bounds) = options.world_bounds {
        if options.viewport.is_some() {
            return Err("Cannot combine world_bounds and viewport".into());
        }
        if !bounds.is_finite()
            || !bounds.size().is_finite()
            || bounds.width() < 0.
            || bounds.height() < 0.
        {
            return Err("Expected finite, ordered world bounds".into());
        }
    }
    if !(0.25..=8.).contains(&options.scale)
        || options.zoom.is_some_and(|z| !z.is_finite() || z <= 0.)
        || !options.padding.is_finite()
        || options.padding < 0.
        || options.viewport.is_some_and(|v| !valid(v))
        || options.width == Some(0)
        || options.height == Some(0)
    {
        return Err("Expected scale 0.25..8, positive zoom and dimensions, nonnegative padding and a finite viewport".into());
    }
    let id = options.circuit.unwrap_or(project.main);
    let definition = project
        .circuit(id)
        .ok_or_else(|| format!("Unknown circuit {id}"))?;
    let circuit = &definition.circuit;
    let settings = Settings {
        theme: options.theme,
        color_scheme: options.scheme,
        language: options.language,
        show_grid: options.show_grid,
        ..Settings::default()
    };
    let sink = SceneSink::with_fonts(options.scale, fonts);
    let mut display = settings.editor_display();
    display.show_live_values = options.show_values;
    let blank = SimulationView::default();
    let mut cache = CircuitCache::default();
    let symbol = options.appearance.then(|| {
        let editor: Editor = Editor::new(
            Project::single(&definition.name, circuit.clone()),
            settings.clone(),
        );
        (editor, definition.editable_appearance())
    });
    let mut draw = |frame: &Viewport| {
        let painter = sink.painter(frame.rect, &settings);
        if let Some((editor, appearance)) = &symbol {
            drawing::appearance(
                &painter,
                frame,
                editor,
                &AppearanceEditor::default(),
                appearance,
                None,
            );
        } else {
            drawing::circuit(
                &painter,
                frame,
                circuit,
                &Default::default(),
                simulation.unwrap_or(&blank),
                &mut cache,
                display,
            );
        }
    };
    i18n::with_language(settings.language, || {
        // Measure at unit zoom before framing. Grid geometry alone misses labels,
        // rotated artwork and dynamic plugin ink. Keep the background out of this pass.
        let crop = options.viewport.or_else(|| {
            options.world_bounds.map(|rect| {
                let rect = rect.expand(options.padding);
                // A point or axis-aligned line can be requested with zero padding.
                rect.shrink2(Vec2F::new(
                    if rect.width() == 0. { -0.5 } else { 0. },
                    if rect.height() == 0. { -0.5 } else { 0. },
                ))
            })
        });
        let mut visual_inspection = None;
        let bounds = if let Some(bounds) = crop
            && !options.inspect_visuals
        {
            bounds
        } else {
            let mut rect = RectF::EMPTY;
            if let Some((_, appearance)) = &symbol {
                let (a, b) = appearance.bounds();
                rect = RectF::from_points(bounds::pos(a), bounds::pos(b));
            } else {
                for c in &circuit.components {
                    rect = rect.union(bounds::bounds(c));
                }
                for w in &circuit.wires {
                    rect.extend_with(bounds::pos(w.a));
                    rect.extend_with(bounds::pos(w.b));
                }
            }
            if rect == RectF::EMPTY {
                rect = RectF::from_center_size(PointF::ZERO, Vec2F::new(320., 200.));
            }
            // Include value badges centered on the outermost wires, even
            // when the final image is a crop or uses a different zoom.
            let clip = if options.inspect_visuals {
                rect.expand(64.)
            } else {
                rect
            };
            let unit = Viewport {
                rect: clip,
                camera: Camera {
                    zoom: 1.,
                    offset: -clip.min.to_vec(),
                },
            };
            draw(&unit);
            if options.inspect_visuals {
                visual_inspection = Some(visuals::inspect(&sink, circuit));
            }
            overlay::draw(&sink, &unit, options.theme, &options.overlays, |_, _| {});
            let scene = sink.take();
            for op in &scene {
                rect = rect.union(op.bounds(&sink));
            }
            sink.recycle(scene);
            crop.unwrap_or_else(|| rect.expand(options.padding))
        };
        let (frame, width, height) = options.frame(bounds)?;
        let viewport = frame.rect;
        let world_viewport = RectF::from_min_max(
            frame.camera.world_at(Vec2F::ZERO).to_point(),
            frame
                .camera
                .world_at(Vec2F::new(width as f32, height as f32) / options.scale)
                .to_point(),
        );
        if !valid(world_viewport) {
            return Err("Invalid world viewport".into());
        }
        drawing::background(
            &sink.painter(viewport, &settings),
            &frame,
            settings.show_grid,
            settings.show_origin_marker,
        );
        draw(&frame);
        // Use the final pass so minimum pixel widths and shaped text follow
        // the actual zoom, output scale and rounded pixel edges.
        let mut visible_overlays = Vec::with_capacity(options.overlays.len());
        let mut clipped_captions = 0;
        let world = |r: RectF| {
            RectF::from_min_max(frame.world(r.min).to_point(), frame.world(r.max).to_point())
        };
        overlay::draw(
            &sink,
            &frame,
            options.theme,
            &options.overlays,
            |shape, caption| {
                visible_overlays.push(world_viewport.intersects(world(shape)));
                if caption.is_some_and(|r| !world_viewport.contains_rect(world(r))) {
                    clipped_captions += 1;
                }
            },
        );
        if let Some(label) = &options.overlay_badge {
            overlay::legend(&sink, viewport, options.theme, label);
        }
        // Keep exact integer dimensions even at fractional scale and nonzero origins.
        let png = cpu::render_sized(&sink, viewport, &sink.take(), width, height, options.scale)?
            .encode_png()
            .map_err(|e| e.to_string())?;
        Ok(RenderedImage {
            png,
            width,
            height,
            viewport,
            world_viewport,
            visible_overlays,
            clipped_captions,
            visual_inspection,
            circuit_id: id,
            circuit_name: definition.name.clone(),
        })
    })
}

#[cfg(test)]
mod tests;
