use crate::shortcuts::ChordUi as _;
use crate::shortcuts::ShortcutCaptions as _;
use crate::{
    canvas::Canvas,
    editor::Editor,
    shortcuts::{Command as Binding, Shortcuts},
};
use crate::{i18n::tr, tf};
use egui::{Modifiers, Response, Ui};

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
        let sink = crate::drawing::EguiCanvasSink::new(&painter);
        logisim_editor::drawing::appearance(
            &sink.painter(),
            &canvas.viewport(),
            editor,
            self,
            &preview,
            world,
        );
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
