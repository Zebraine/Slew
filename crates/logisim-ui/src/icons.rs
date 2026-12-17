//! Interaction for the shared vector icons.
use crate::drawing::{EguiCanvasSink, logical_rect};
use egui::{Color32, Rect, Response, Sense, Ui};
pub(crate) use logisim_editor::drawing::icons::{ComponentIcon, Icon};

pub(crate) fn button(ui: &mut Ui, icon: Icon, selected: bool, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(
            egui::Vec2::splat(crate::theme::metrics(ui.ctx()).icon_button),
            Sense::click(),
        );
        let visuals = ui.style().interact_selectable(&response, selected);
        if response.hovered() || selected || response.has_focus() {
            ui.painter()
                .rect_filled(rect.shrink(1.0), 4, visuals.bg_fill);
        }
        crate::theme::focus_ring(ui, &response);
        let color = if selected {
            crate::theme::colors(ui.ctx()).base
        } else if enabled {
            crate::theme::palette(ui.ctx()).ink
        } else {
            crate::theme::palette(ui.ctx()).muted
        };
        paint(ui.painter(), rect.shrink(rect.width() * 0.25), icon, color);
        response
    })
    .inner
}

pub(crate) fn named_button(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    name: &str,
) -> Response {
    let response = button(ui, icon, selected, enabled);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), name)
    });
    response.on_hover_text(name).on_disabled_hover_text(name)
}

pub(crate) fn paint(p: &egui::Painter, r: Rect, icon: Icon, color: Color32) {
    logisim_editor::drawing::icons::paint(
        &EguiCanvasSink::new(p).painter(),
        logical_rect(r),
        icon,
        ink(color),
    );
}
fn ink(color: Color32) -> logisim_editor::Rgba8 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    logisim_editor::Rgba8::new(r, g, b, a)
}
pub(crate) fn component(icon: ComponentIcon<'_>, p: &egui::Painter, r: Rect, color: Color32) {
    icon.paint(
        &EguiCanvasSink::new(p).painter(),
        logical_rect(r),
        ink(color),
    );
}
