//! Platform input, popup widgets and rendering for the shared circuit editor.
use crate::{
    canvas::Canvas, drawing, i18n::tr, shortcuts::ShortcutCaptions as _, simulation::SignalUi as _,
    tf,
};
use egui::{Modifiers, Response, Ui};
use logisim_core::Kind;
#[cfg(test)]
pub(crate) use logisim_editor::editor::CLIPBOARD_MARKER;
pub(crate) use logisim_editor::editor::{Tool, supported_gate_size};
pub(crate) type Editor = logisim_editor::Editor<RenderCache>;

#[derive(Default)]
pub(crate) struct RenderCache {
    pub thumbnails: drawing::thumbnails::Thumbnails,
    drawing_cache: drawing::CircuitCache,
}
impl logisim_editor::editor::ProjectObserver for RenderCache {
    fn advance(&mut self, before: &logisim_core::Project, after: &logisim_core::Project) {
        self.thumbnails.advance(before, after);
    }
}
pub(crate) trait EditorUi {
    fn selected_wire_net_size(&mut self) -> usize;
    fn show(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        response: &Response,
        libraries: &[logisim_core::plugin::api::presentation::Library],
        preferences: &mut crate::Settings,
    );
}
impl EditorUi for Editor {
    fn selected_wire_net_size(&mut self) -> usize {
        self.observer
            .drawing_cache
            .geometry
            .synchronize(&self.session.circuit, &self.session.selection);
        self.observer.drawing_cache.geometry.selected_net().len()
    }
    fn show(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        response: &Response,
        libraries: &[logisim_core::plugin::api::presentation::Library],
        preferences: &mut crate::Settings,
    ) {
        let keyboard = ui.is_enabled()
            && !crate::shortcuts::popup_open(ui.ctx())
            && (response.has_focus()
                || (response.hovered() && !ui.ctx().egui_wants_keyboard_input()));

        self.canvas_focus(keyboard, ui.input(|i| i.focused), libraries);
        if keyboard {
            if self.simulation.typing() {
                ui.input_mut(|input| {
                    input.events.retain(|e| {
                        !self
                            .simulation
                            .keyboard_event(crate::shortcuts::translate(e))
                    })
                });
            } else {
                let mods = ui.input(|i| crate::shortcuts::logical_modifiers(i.modifiers));
                self.edit_keys(mods, |key| {
                    ui.input_mut(|i| {
                        i.consume_key(Modifiers::NONE, crate::shortcuts::edit_key(key))
                    })
                });
            }
        }

        let mut input = canvas.input(ui, response);
        input.panning = !self.simulation.typing() && ui.input(|i| i.key_down(egui::Key::Space));
        let pointer = input.pointer;
        let tolerance = input.tolerance();
        if self.interact(&input, libraries) {
            response.request_focus();
        }
        if response.hovered()
            && let Some(p) = pointer
            && let Some(hover) = self.signal_hover(input.world(p), tolerance, libraries)
        {
            response.clone().on_hover_ui_at_pointer(|ui| {
                if let Some(label) = hover.label {
                    ui.label(label);
                }
                if let Some(signal) = hover.signal {
                    signal.pill(ui);
                }
            });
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

        if let Some(marker) = self.take_clipboard() {
            ui.ctx().copy_text(marker.to_owned());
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
            &mut self.observer.drawing_cache,
            self.display,
        );

        use logisim_editor::drawing::CanvasCursor;
        let sink = drawing::EguiCanvasSink::new(&painter);
        input.blocked = crate::shortcuts::popup_open(ui.ctx());
        if let Some(cursor) = logisim_editor::drawing::overlays(&sink.painter(), self, &input) {
            ui.ctx().set_cursor_icon(match cursor {
                CanvasCursor::Crosshair => egui::CursorIcon::Crosshair,
                CanvasCursor::PointingHand => egui::CursorIcon::PointingHand,
                CanvasCursor::Grab => egui::CursorIcon::Grab,
            });
        }
    }
}
#[cfg(test)]
mod tests;
