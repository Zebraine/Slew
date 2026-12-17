use crate::shortcuts::ChordUi as _;
use crate::shortcuts::ShortcutCaptions as _;
use crate::{
    artwork,
    canvas::Canvas,
    editor::Editor,
    shortcuts::{Command as Binding, Shortcuts},
    theme,
};
use crate::{i18n::tr, tf};
use egui::{Modifiers, Rect, Response, Stroke, Ui, Vec2};

use logisim_core::{Artwork, Point};
pub(crate) use logisim_editor::appearance::{AppearanceEditor, Command, Target, Tool};
pub(crate) trait Caption {
    fn caption(self, shortcuts: &Shortcuts, ui: &Ui) -> String;
}
impl Caption for Command {
    fn caption(self, shortcuts: &Shortcuts, ui: &Ui) -> String {
        let binding = match self {
            Self::Cut => Binding::AppearanceCut,
            Self::Copy => Binding::AppearanceCopy,
            Self::Paste => Binding::AppearancePaste,
            Self::Duplicate => Binding::AppearanceDuplicate,
            Self::All => Binding::AppearanceSelectAll,
            Self::Raise => Binding::AppearanceRaise,
            Self::Lower => Binding::AppearanceLower,
            Self::Front => Binding::AppearanceFront,
            Self::Back => Binding::AppearanceBack,
            Self::Delete => return tr("Delete").to_owned(),
            Self::AddVertex => return tr("Add Vertex").to_owned(),
            Self::RemoveVertex => return tr("Remove Vertex").to_owned(),
        };
        shortcuts.caption(binding, ui)
    }
}

pub(crate) trait AppearanceUi {
    fn toolbar(&mut self, ui: &mut Ui, editor: &mut Editor);
    fn publish(&mut self, ui: &Ui);
    fn edit_menu(&mut self, ui: &mut Ui, editor: &mut Editor, shortcuts: &Shortcuts);
    fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        canvas: &mut Canvas,
        response: &Response,
        shortcuts: &Shortcuts,
    );
}
impl AppearanceUi for AppearanceEditor {
    fn toolbar(&mut self, ui: &mut Ui, editor: &mut Editor) {
        ui.horizontal_wrapped(|ui| {
            for tool in [
                Tool::Select,
                Tool::Text,
                Tool::Line,
                Tool::Curve,
                Tool::Polyline,
                Tool::Rect,
                Tool::Rounded,
                Tool::Ellipse,
                Tool::Polygon,
            ] {
                if ui
                    .selectable_label(self.tool == tool, tr(tool.name()))
                    .clicked()
                {
                    self.set_tool(editor, tool);
                }
            }
            ui.separator();
            ui.checkbox(&mut self.snap, tr("Snap"));
            if ui.button(tr("Circuit layout")).clicked() {
                self.leave(editor);
            }
            ui.weak(if editor.session.circuit.appearance.is_some() {
                tr("Custom appearance")
            } else {
                tr("Default appearance")
            });
        });
    }

    fn publish(&mut self, ui: &Ui) {
        if let Some(marker) = self.take_clipboard() {
            ui.ctx().copy_text(marker.into());
        }
    }
    fn edit_menu(&mut self, ui: &mut Ui, editor: &mut Editor, shortcuts: &Shortcuts) {
        if ui
            .add_enabled(
                editor.can_undo(),
                egui::Button::new(shortcuts.caption(Binding::AppearanceUndo, ui)),
            )
            .clicked()
        {
            self.history(editor, Editor::undo);
            ui.close();
        }
        if ui
            .add_enabled(
                editor.can_redo(),
                egui::Button::new(shortcuts.caption(Binding::AppearanceRedo, ui)),
            )
            .clicked()
        {
            self.history(editor, Editor::redo);
            ui.close();
        }
        ui.separator();
        let selected = self.has_selected_shape();
        for (command, enabled) in [
            (Command::Cut, selected),
            (Command::Copy, selected),
            (Command::Paste, !self.clipboard.is_empty()),
            (Command::Duplicate, selected),
            (Command::Delete, selected),
            (Command::All, true),
            (Command::Raise, selected),
            (Command::Lower, selected),
            (Command::Front, selected),
            (Command::Back, selected),
            (Command::AddVertex, self.can_edit_vertex(editor, false)),
            (Command::RemoveVertex, self.can_edit_vertex(editor, true)),
        ] {
            if ui
                .add_enabled(enabled, egui::Button::new(command.caption(shortcuts, ui)))
                .clicked()
            {
                self.command(editor, command);
                ui.close();
            }
        }
        self.publish(ui);
    }
    fn show(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        canvas: &mut Canvas,
        response: &Response,
        shortcuts: &Shortcuts,
    ) {
        let input = canvas.input(ui, response);
        let world = input.pointer.map(|p| input.world(p));
        let interactive = !input.blocked;
        if interactive
            && (response.has_focus()
                || (response.hovered() && !ui.ctx().egui_wants_keyboard_input()))
        {
            self.edit_keys(editor, |key| {
                use logisim_editor::input::EditKey::*;
                let native = crate::shortcuts::edit_key(key);
                match key {
                    Delete | Left | Right | Up | Down => {
                        crate::shortcuts::Chord::consume(ui, Modifiers::NONE, native)
                    }
                    _ => ui.input_mut(|i| i.consume_key(Modifiers::NONE, native)),
                }
            });
        }
        if !editor.session.context.appearance_mode {
            return;
        }

        self.interact(editor, &input);
        let preview = self.preview(editor);
        let painter = ui.painter_at(canvas.rect);
        let accent = theme::colors(painter.ctx()).base;
        let custom = editor.session.circuit.appearance.is_some();
        let contrast = theme::ArtworkContrast::new(
            theme::palette(painter.ctx()),
            painter.pixels_per_point(),
            custom && editor.display.dark_artwork_contrast,
        );
        for shape in &preview.shapes {
            artwork::paint(
                &painter,
                canvas,
                shape,
                |p| p,
                0.0,
                contrast.filter(|_| !self.selected.contains(&Target::Shape(shape.id))),
            );
        }
        for (id, at) in &preview.ports {
            let output = editor
                .session
                .circuit
                .component(*id)
                .is_some_and(|p| p.output);
            let center = canvas.screen(*at);
            let radius = if output { 5.0 } else { 4.0 } * canvas.camera.zoom;
            let stroke = Stroke::new(1.5, accent);
            if output {
                painter.circle_stroke(center, radius, stroke);
            } else {
                painter.rect_stroke(
                    Rect::from_center_size(center, Vec2::splat(radius * 2.0)),
                    0.0,
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
            painter.circle_filled(center, 2.0, accent);
        }
        let center = canvas.screen(preview.anchor);
        let green = crate::theme::palette(painter.ctx()).success;
        painter.circle_stroke(center, 4.0 * canvas.camera.zoom, Stroke::new(1.7, green));
        painter.line_segment(
            [
                center,
                canvas.screen(preview.anchor + preview.facing.transform(Point::new(14, 0))),
            ],
            Stroke::new(1.7, green),
        );
        for target in &self.selected {
            let handles = match target {
                Target::Shape(id) => preview
                    .shapes
                    .iter()
                    .find(|s| s.id == *id)
                    .map(|s| s.geometry.handles())
                    .unwrap_or_default(),
                Target::Port(id) => preview.ports.get(id).copied().into_iter().collect(),
                Target::Anchor => vec![preview.anchor],
            };
            for (i, at) in handles.into_iter().enumerate() {
                let rect = Rect::from_center_size(canvas.screen(at), Vec2::splat(7.0));
                painter.rect_filled(
                    rect,
                    1.0,
                    if self.vertex
                        == match target {
                            Target::Shape(id) => Some((*id, i)),
                            _ => None,
                        }
                    {
                        accent
                    } else {
                        theme::palette(painter.ctx()).surface
                    },
                );
                painter.rect_stroke(
                    rect,
                    1.0,
                    Stroke::new(1.0, accent),
                    egui::StrokeKind::Middle,
                );
            }
        }
        if let Some((start, end)) = self.marquee() {
            painter.rect_stroke(
                Rect::from_two_pos(
                    canvas.screen_vec(crate::canvas::vector(start)),
                    canvas.screen_vec(crate::canvas::vector(end)),
                ),
                0.0,
                Stroke::new(1.0, accent),
                egui::StrokeKind::Middle,
            );
        }

        let drawing = self.drawing(world);
        if let Some(geometry) = drawing {
            artwork::paint(
                &painter,
                canvas,
                &Artwork {
                    id: 0,
                    geometry,
                    paint: self.paint.clone(),
                },
                |p| p,
                0.0,
                None,
            );
        }
        response.context_menu(|ui| self.edit_menu(ui, editor, shortcuts));
        self.publish(ui);
        if response.hovered()
            && let Some(world) = world
            && let Some(Target::Port(id)) = Self::hit(&preview, world, 4.0 / canvas.camera.zoom)
            && let Some(pin) = editor.session.circuit.component(id)
        {
            response.clone().on_hover_text(tf!(
                "{} · {} · {} bit(s) · Pin ({}, {})",
                pin.label,
                tr(if pin.output { "Output" } else { "Input" }),
                pin.bits,
                pin.position.x,
                pin.position.y
            ));
        }
    }
}
