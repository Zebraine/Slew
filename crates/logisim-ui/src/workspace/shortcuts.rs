//! Translate window events without holding the input lock during command dispatch.
use crate::{
    Workspace,
    editor::RenderCache,
    shortcuts::{Command, translate},
};
use egui::{Response, Ui};
use logisim_editor::workspace::shortcuts::{Commands, Focus};

impl Workspace {
    pub(crate) fn commands(&mut self) -> Commands<'_, RenderCache> {
        Commands {
            editor: &mut self.editor,
            appearance: &mut self.appearance,
            file_actions: &mut self.file_actions,
            name_dialog: &mut self.name_dialog,
        }
    }
    pub(super) fn command_enabled(&self, c: Command) -> bool {
        Commands::command_enabled(&self.editor, &self.appearance, c)
    }
    pub(super) fn run_command(&mut self, c: Command) {
        self.commands().run_command(c);
    }
    pub(super) fn dispatch_shortcuts(&mut self, ui: &Ui, response: &Response) {
        let focus = Focus {
            disabled: !ui.is_enabled(),
            modal: self.dialog_open(),
            popup: crate::shortcuts::popup_open(ui.ctx()),
            text_edit: ui.ctx().text_edit_focused(),
            window_focused: ui.input(|i| i.focused),
            canvas_focused: response.has_focus(),
            canvas_hovered: response.hovered(),
            wants_keyboard: ui.ctx().egui_wants_keyboard_input(),
            mac: ui.ctx().os().is_mac(),
        };
        let bindings = self.preferences.shortcuts;
        let mut events = ui.input_mut(|input| std::mem::take(&mut input.events));
        self.commands()
            .dispatch(focus, &bindings, &mut events, translate);
        ui.input_mut(|input| input.events = events);
    }
}
