//! Widget adapters for the portable settings registry.
use super::*;
use crate::theme::{AccentUi as _, SignalPaletteUi as _};
use crate::{Accent, Density};
use egui::Ui;

pub(super) use logisim_editor::settings::registry::{Category, Control, Entry, REGISTRY};

pub(super) trait EntryUi {
    fn show(
        &self,
        ui: &mut Ui,
        values: &mut Settings,
        draft: &mut Option<u32>,
        wasmtime_available: bool,
    );
}
impl EntryUi for Entry {
    fn show(
        &self,
        ui: &mut Ui,
        values: &mut Settings,
        draft: &mut Option<u32>,
        wasmtime_available: bool,
    ) {
        match self.control {
            Control::Language => choice(ui, &mut values.language, Language::ALL, |v| {
                v.name().to_owned()
            }),
            Control::Density => choice(ui, &mut values.density, Density::ALL, |v| {
                v.label().to_owned()
            }),
            Control::Theme => choice(
                ui,
                &mut values.theme,
                [crate::ThemeMode::Light, crate::ThemeMode::Dark],
                |mode| {
                    tr(match mode {
                        crate::ThemeMode::Light => "Light",
                        crate::ThemeMode::Dark => "Dark",
                    })
                    .to_owned()
                },
            ),
            Control::Accent => {
                swatches(
                    ui,
                    Accent::ALL.map(|a| (a.colors(values.theme).base, a.label())),
                );
                choice(ui, &mut values.accent, Accent::ALL, |v| {
                    v.label().to_owned()
                })
            }
            Control::SignalPalette => {
                palette_preview(ui, values.signal_palette);
                choice(ui, &mut values.signal_palette, SignalPalette::ALL, |v| {
                    v.name().to_owned()
                })
            }
            Control::Scale => choice(ui, &mut values.ui_scale, UiScale::ALL, |v| {
                format!("{}%", v.percent())
            }),
            Control::Zoom => choice(
                ui,
                &mut values.default_zoom,
                [DefaultZoom::Fit, DefaultZoom::Actual],
                |v| match v {
                    DefaultZoom::Fit => tr("Fit to canvas").to_owned(),
                    DefaultZoom::Actual => "100%".into(),
                },
            ),
            Control::WasmEngine => {
                use WasmEnginePreference::{Wasmi, Wasmtime};
                choice_with_disabled(
                    ui,
                    &mut values.wasm_engine,
                    [Wasmi, Wasmtime],
                    |engine| match engine {
                        Wasmi => "wasmi".into(),
                        Wasmtime => tr("Wasmtime (default)").into(),
                    },
                    (!wasmtime_available)
                        .then_some((Wasmtime, tr("This build does not include Wasmtime."))),
                );
            }
            Control::Mode => choice(ui, &mut values.simulation_mode, SimulationMode::ALL, |v| {
                v.name().to_owned()
            }),
            Control::Toggle(field) => {
                let current = field(values);
                let label = tr(if *current { "On" } else { "Off" });
                let response = ui.checkbox(current, label);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        ui.is_enabled(),
                        *current,
                        tr(self.label),
                    )
                });
                theme::focus_ring(ui, &response);
            }
            Control::ProbeRadix => choice(
                ui,
                &mut values.default_probe_radix,
                logisim_core::Radix::ALL,
                |v| tr(v.name()).to_owned(),
            ),
            Control::GateSize => {
                use logisim_core::GateSize::{Medium, Narrow, Wide};
                choice(
                    ui,
                    &mut values.default_gate_size,
                    [Narrow, Medium, Wide],
                    |v| tr(v.name()).to_owned(),
                )
            }
            Control::FontFamily => choice(
                ui,
                &mut values.default_font_family,
                [FontPreset::Dialog, FontPreset::Monospace, FontPreset::Serif],
                |v| tr(v.family()).to_owned(),
            ),
            Control::FontStyle => {
                let italic = ui.checkbox(&mut values.default_font_italic, tr("Italic"));
                theme::focus_ring(ui, &italic);
                let bold = ui.checkbox(&mut values.default_font_bold, tr("Bold"));
                theme::focus_ring(ui, &bold);
            }
            Control::FontSize => {
                let mut auto = values.default_font_size.is_none();
                let mut size = values.default_font_size.unwrap_or(14);
                let number = ui.add_enabled(
                    !auto,
                    egui::DragValue::new(&mut size)
                        .range(Settings::DEFAULT_FONT_SIZE_RANGE)
                        .update_while_editing(false),
                );
                theme::focus_ring(ui, &number);
                let toggle = ui.checkbox(&mut auto, tr("Auto"));
                theme::focus_ring(ui, &toggle);
                values.default_font_size = (!auto).then_some(size);
            }
            Control::Integer(field, ref range) => {
                let r = ui.add(
                    egui::DragValue::new(field(values))
                        .range(range.clone())
                        .update_while_editing(false),
                );
                theme::focus_ring(ui, &r);
            }
            Control::AutosaveMinutes => {
                let r = ui.add_enabled(
                    values.files.autosave,
                    egui::DragValue::new(&mut values.files.autosave_minutes)
                        .range(1..=30)
                        .update_while_editing(false),
                );
                theme::focus_ring(ui, &r);
            }
            Control::RecentLimit => {
                let r = ui.add(
                    egui::DragValue::new(&mut values.workspace.recent_limit)
                        .range(1..=20)
                        .update_while_editing(false),
                );
                theme::focus_ring(ui, &r);
            }
            Control::Frequency => {
                let mut hz = draft.unwrap_or(values.tick_hz.get());
                let r = ui.add(
                    egui::DragValue::new(&mut hz)
                        .range(1..=crate::MAX_TICK_HZ)
                        .suffix(" Hz")
                        .update_while_editing(false),
                );
                if r.changed() || draft.is_some() {
                    if r.dragged() {
                        *draft = Some(hz);
                    } else {
                        values.tick_hz = TickHz::new(hz).expect("bounded frequency control");
                        *draft = None;
                    }
                }
                theme::focus_ring(ui, &r);
            }
        }
    }
}
fn palette_preview(ui: &mut Ui, palette: SignalPalette) {
    use crate::SignalTone::*;
    let tones = [
        (Low, "Low signal"),
        (High, "High signal"),
        (Bus, "Bus signal"),
        (Unknown, "Unknown signal"),
        (Error, "Signal error"),
        (WidthMismatch, "Width mismatch"),
    ];
    let mode = theme::palette(ui.ctx()).mode;
    swatches(
        ui,
        tones.map(|(tone, key)| (palette.color(mode, tone), tr(key))),
    );
}

fn swatches<const N: usize>(ui: &mut Ui, swatches: [(egui::Color32, &str); N]) {
    let cell = egui::vec2(14., theme::metrics(ui.ctx()).control);
    let (area, _) = ui.allocate_exact_size(
        egui::vec2(cell.x * swatches.len() as f32, cell.y),
        egui::Sense::hover(),
    );
    for (i, (color, label)) in swatches.into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(area.min + egui::vec2(i as f32 * cell.x, 0.), cell);
        ui.painter().circle_filled(rect.center(), 4.5, color);
        ui.interact(
            rect,
            ui.make_persistent_id(("swatch", i)),
            egui::Sense::hover(),
        )
        .on_hover_text(label);
    }
}

fn choice<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    current: &mut T,
    options: [T; N],
    label: impl Fn(T) -> String,
) {
    choice_with_disabled(ui, current, options, label, None);
}

fn choice_with_disabled<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    current: &mut T,
    options: [T; N],
    label: impl Fn(T) -> String,
    disabled: Option<(T, &str)>,
) {
    let r = egui::ComboBox::from_id_salt("choice")
        .width(ui.available_width().clamp(88.0, 156.0))
        .selected_text(label(*current))
        .show_ui(ui, |ui| {
            for value in options {
                if let Some((_, reason)) = disabled.filter(|(option, _)| *option == value) {
                    ui.add_enabled(
                        false,
                        egui::Button::selectable(*current == value, label(value)),
                    )
                    .on_disabled_hover_text(reason);
                } else {
                    ui.selectable_value(current, value, label(value));
                }
            }
        })
        .response;
    theme::focus_ring(ui, &r);
}
