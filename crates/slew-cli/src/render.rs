//! Shared export path for one-shot renders, sessions and Python scripts.
use crate::{Error, Reference, Result, Service, memory::Category, native, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::{AgentIdKind, Kind};
use slew_editor::{ColorScheme, Language, PointF, RectF, ThemeMode, Vec2F};
use slew_render::{
    headless::{RenderOptions, VisualInspection, render_project_png_with_fonts},
    text::Fonts,
};
use std::path::PathBuf;

mod annotations;
use annotations::{Focus, Overlays};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryView {
    target: Reference,
    address: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Render {
    pub(crate) session: String,
    output: PathBuf,
    #[serde(default, deserialize_with = "supplied")]
    circuit: Option<Value>,
    #[serde(default)]
    appearance: bool,
    #[serde(default, deserialize_with = "supplied")]
    theme: Option<String>,
    #[serde(default)]
    scheme: ColorScheme,
    #[serde(default, deserialize_with = "supplied")]
    language: Option<String>,
    #[serde(default, deserialize_with = "supplied")]
    scale: Option<f32>,
    #[serde(default, deserialize_with = "supplied")]
    zoom: Option<f32>,
    #[serde(default, deserialize_with = "supplied")]
    width: Option<u32>,
    #[serde(default, deserialize_with = "supplied")]
    height: Option<u32>,
    #[serde(default, deserialize_with = "supplied")]
    padding: Option<f32>,
    #[serde(default, deserialize_with = "supplied")]
    show_grid: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    show_values: Option<bool>,
    #[serde(default)]
    inspect_visuals: bool,
    #[serde(default, deserialize_with = "supplied")]
    viewport: Option<[f32; 4]>,
    #[serde(default, deserialize_with = "supplied")]
    focus: Option<Focus>,
    #[serde(default, deserialize_with = "supplied")]
    overlays: Option<Overlays>,
    #[serde(default, deserialize_with = "supplied")]
    include_simulation: Option<bool>,
    #[serde(default, deserialize_with = "annotations::nonempty")]
    memory_views: Vec<MemoryView>,
    #[serde(default)]
    instance_path: Vec<Value>,
    #[serde(default)]
    force: bool,
}

impl Render {
    pub(crate) fn execute(self, service: &Service) -> Result<Value> {
        if self.appearance && self.inspect_visuals {
            return Err(Error::invalid(
                "Cannot combine appearance with inspect_visuals.",
            ));
        }
        if self.appearance && !self.memory_views.is_empty() {
            return Err(Error::invalid(
                "Cannot combine appearance with memory_views.",
            ));
        }
        if self.appearance && (self.focus.is_some() || self.overlays.is_some()) {
            return Err(Error::invalid(
                "Cannot combine appearance with focus or overlays.",
            ));
        }
        if self.focus.is_some() && self.viewport.is_some() {
            return Err(Error::invalid("Cannot combine focus and viewport."));
        }
        let doc = service
            .sessions
            .get(&self.session)
            .ok_or_else(crate::unknown_session)?;
        if slew_file::ProjectFormat::binding(&doc.path) != slew_file::ProjectFormat::Lrs {
            return Err(Error::invalid("Render requires a native .lrs project."));
        }
        let path = service.new_output(&self.output, "png")?;
        native::check_target(&path, self.force)?;
        let defaults = RenderOptions::default();
        let mut options = RenderOptions {
            circuit: self
                .circuit
                .as_ref()
                .map(|c| doc.circuit_id(c))
                .transpose()?,
            appearance: self.appearance,
            theme: match self.theme.as_deref() {
                None => defaults.theme,
                Some("light") => ThemeMode::Light,
                Some("dark") => ThemeMode::Dark,
                _ => return Err(Error::invalid("Expected theme light or dark.")),
            },
            scheme: self.scheme,
            language: Language::from_code(self.language.as_deref().unwrap_or("en"))
                .ok_or_else(|| Error::invalid("Expected language en or zh-CN."))?,
            scale: self.scale.unwrap_or(defaults.scale),
            zoom: self.zoom,
            width: self.width,
            height: self.height,
            padding: self.padding.unwrap_or(defaults.padding),
            show_grid: self.show_grid.unwrap_or(defaults.show_grid),
            show_values: self.show_values.unwrap_or(defaults.show_values),
            inspect_visuals: self.inspect_visuals,
            viewport: self
                .viewport
                .map(|[x, y, w, h]| RectF::from_min_size(PointF::new(x, y), Vec2F::new(w, h))),
            ..defaults
        };
        let simulated = self.include_simulation.unwrap_or(doc.simulation.is_some());
        if !options.show_values && (!simulated || self.appearance) {
            return Err(Error::invalid(
                "show_values=false requires a simulated circuit view.",
            ));
        }
        let mut lease = service.cache.memory.try_reserve(0, Category::Runtimes)?;
        let view = if simulated {
            let runtime = doc
                .simulation
                .as_ref()
                .ok_or_else(crate::simulation_not_open)?;
            let (id, mut view) = runtime.render_view(
                &doc.project,
                &self.instance_path,
                options.circuit,
                &mut lease,
            )?;
            // Resolve against the selected instance and change only this export's snapshot.
            for window in self.memory_views {
                let (_, part) = window
                    .target
                    .resolve(&doc.project, AgentIdKind::Component, Some(id))
                    .map_err(annotations::selector_error)?;
                let ram = doc
                    .project
                    .circuit(id)
                    .and_then(|d| d.circuit.component(part))
                    .expect("resolved memory view target");
                if ram.kind != Kind::Ram || !view.memories.contains_key(&part) {
                    return Err(Error::invalid("memory_views requires a live RAM target."));
                }
                if window.address >= ram.memory_capacity() {
                    return Err(Error::invalid("memory_views address exceeds RAM capacity."));
                }
                if view.memory_views.insert(part, window.address).is_some() {
                    return Err(Error::invalid("Supply only one memory view per RAM."));
                }
            }
            options.circuit = Some(id);
            Some(view)
        } else {
            if !self.memory_views.is_empty() {
                return Err(Error::invalid("memory_views requires a live simulation."));
            }
            if !self.instance_path.is_empty() {
                return Err(Error::invalid("instance_path requires a live simulation."));
            }
            None
        };
        let fonts = &service.cache.fonts;
        let electrical_scope = self.overlays.as_ref().and_then(Overlays::scope);
        let categories = annotations::prepare(doc, fonts, self.focus, self.overlays, &mut options)?;
        let image = render_project_png_with_fonts(
            &doc.project,
            view.as_ref(),
            &options,
            fonts.get_or_init(Fonts::default).clone(),
        )
        .map_err(Error::invalid)?;
        let mut result = native::write_output(&path, &image.png, self.force)?;
        result["bytes"] = image.png.len().into();
        result["width"] = image.width.into();
        result["height"] = image.height.into();
        let rect = image.world_viewport;
        result["world_viewport"] = json!([[rect.min.x, rect.min.y], [rect.max.x, rect.max.y]]);
        if let Some(report) = image.visual_inspection {
            result["visual_inspection"] = visuals(report);
        }
        if let Some(scope) = electrical_scope {
            result["overlay_electrical_scope"] = json!(scope);
        }
        if let Some(categories) = categories {
            let (counts, visible, omitted) = categories.counts(&image.visible_overlays);
            result["overlay_counts"] = json!(counts);
            result["visible_overlay_counts"] = json!(visible);
            result["omitted_overlays"] = omitted.into();
            result["clipped_captions"] = image.clipped_captions.into();
        }
        result["circuit_id"] = image.circuit_id.into();
        result["circuit_name"] = image.circuit_name.into();
        result["simulated"] = simulated.into();
        result["ticks"] = view.map_or(0, |v| v.ticks).into();
        Ok(result)
    }
}

fn visuals(report: VisualInspection) -> Value {
    let bounds = |r: RectF| [[r.min.x, r.min.y], [r.max.x, r.max.y]];
    let mut result = json!({"text_count":report.text_count,"text_overlap_count":report.text_overlap_count,
        "wire_text_collision_count":report.wire_text_collision_count,"truncated":report.truncated});
    result["text_overlaps"] = report
        .text_overlaps
        .iter()
        .map(|v| json!({"a_text":v.a_text,"b_text":v.b_text,"bounds":bounds(v.bounds)}))
        .collect();
    result["wire_text_collisions"] = report
        .wire_text_collisions
        .iter()
        .map(|v| {
            let [from, to] = bounds(v.segment);
            json!({"wire_id":v.wire_id,"text":v.text,"from":from,"to":to,"bounds":bounds(v.bounds)})
        })
        .collect();
    result
}
