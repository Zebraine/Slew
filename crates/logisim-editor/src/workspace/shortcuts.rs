//! Ordered workspace commands. A batch can change scope or open a modal mid-stream.
use crate::{
    FileAction, KeyEvent, SimulationAction,
    appearance::{AppearanceEditor, Command as Art},
    editor::{CLIPBOARD_MARKER, Editor, ProjectObserver, Tool},
    project::NameDialog,
    shortcuts::{Command, Scope, ShortcutEvent, Shortcuts},
};
use logisim_core::Kind;

#[derive(Default, Clone, Copy)]
pub struct Focus {
    pub disabled: bool,
    pub modal: bool,
    pub popup: bool,
    pub text_edit: bool,
    pub window_focused: bool,
    pub canvas_focused: bool,
    pub canvas_hovered: bool,
    pub wants_keyboard: bool,
    pub mac: bool,
}
impl Focus {
    pub fn canvas_active(self) -> bool {
        self.canvas_focused || (self.canvas_hovered && !self.wants_keyboard)
    }
    fn accepts(self) -> bool {
        self.window_focused && !self.disabled && !self.modal && !self.popup && !self.text_edit
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    Key(KeyEvent),
    Copy,
    Cut,
    Paste(&'a str),
    Text(&'a str),
    Ime,
    Other,
}
impl Event<'_> {
    fn shortcut(self) -> Option<ShortcutEvent> {
        Some(match self {
            Self::Key(k) if k.pressed => ShortcutEvent::Key(k.key, k.modifiers),
            Self::Copy => ShortcutEvent::Copy,
            Self::Cut => ShortcutEvent::Cut,
            Self::Paste(text) => ShortcutEvent::Paste {
                local_selection: text == CLIPBOARD_MARKER,
            },
            _ => return None,
        })
    }
}

pub struct Commands<'a, O: ProjectObserver = ()> {
    pub editor: &'a mut Editor<O>,
    pub appearance: &'a mut AppearanceEditor,
    pub file_actions: &'a mut Vec<FileAction>,
    pub name_dialog: &'a mut Option<NameDialog>,
}
impl<O: ProjectObserver> Commands<'_, O> {
    pub fn finish_edit(&mut self) {
        self.appearance.cancel();
        self.editor.cancel_gesture();
        self.editor.commit_properties();
        self.editor.sync_project();
    }
    /// Leave unhandled events in order for text fields, terminal input and component shortcuts.
    pub fn dispatch<T>(
        &mut self,
        focus: Focus,
        bindings: &Shortcuts,
        events: &mut Vec<T>,
        translate: impl Fn(&T) -> Event<'_>,
    ) {
        if !focus.accepts()
            || self.editor.simulation.plugin_keyboard.is_some()
            || events.iter().any(|e| matches!(translate(e), Event::Ime))
        {
            return;
        }
        let terminal = self.editor.simulation.keyboard_focus.is_some();
        let mut clipboard_commands = Vec::new();
        events.retain(|event| {
            if self.name_dialog.is_some() || self.editor.project_error.is_some() {
                return true;
            }
            let scope = if self.editor.session.context.appearance_mode {
                Scope::Appearance
            } else {
                Scope::Canvas
            };
            let Some(shortcut) = translate(event).shortcut() else {
                return true;
            };
            let Some(command) = shortcut.resolve(bindings, scope, focus.mac, terminal) else {
                return true;
            };
            if command.scope() != Scope::Global && !focus.canvas_active() {
                return true;
            }
            use Command::*;
            // Some backends deliver both the physical shortcut and its native
            // clipboard event. Publish/cut/paste once in the receiving editor.
            if matches!(
                command,
                Copy | Cut | Paste | AppearanceCopy | AppearanceCut | AppearancePaste
            ) {
                if clipboard_commands.contains(&command) {
                    return false;
                }
                clipboard_commands.push(command);
            }
            if Self::command_enabled(self.editor, self.appearance, command) {
                self.run_command(command);
            }
            false
        });
    }
    pub fn command_enabled(editor: &Editor<O>, appearance: &AppearanceEditor, c: Command) -> bool {
        use Command::*;

        match c {
            Undo | AppearanceUndo => editor.can_undo(),
            Redo | AppearanceRedo => editor.can_redo(),
            Cut | Copy | Duplicate => !editor.session.selection.is_empty(),
            Paste => editor.can_paste(),
            AppearanceCut | AppearanceCopy | AppearanceDuplicate | AppearanceRaise
            | AppearanceLower | AppearanceFront | AppearanceBack => appearance.has_selected_shape(),
            AppearancePaste => !appearance.clipboard.is_empty(),
            AppearanceSelectAll => true,
            ToolRotate => editor.can_rotate(),
            ReturnParent => !editor.session.context.path.is_empty(),
            Step => !editor.simulation.view.enabled && !editor.simulation.view.limited,
            Tick => editor.simulation.can_tick(),
            AutomaticTicks => editor.simulation.view.has_clocks,
            New | Open | Save | SaveAs | Exit | SelectAll | AddCircuit | ToggleAppearance
            | ToolSelect | ToolPoke | ToolWire | ToolText | ToolTunnel | Toggle | Reset => true,
        }
    }
    pub fn run_command(&mut self, c: Command) {
        use Command::*;
        match c {
            New => self.file_actions.push(FileAction::New),
            Open => self.file_actions.push(FileAction::Open),
            Save => self.file_actions.push(FileAction::Save),
            SaveAs => self.file_actions.push(FileAction::SaveAs),
            Exit => self.file_actions.push(FileAction::Close),
            AppearanceUndo => self.appearance.history(self.editor, Editor::undo),
            AppearanceRedo => self.appearance.history(self.editor, Editor::redo),
            AppearanceCut => self.appearance.command(self.editor, Art::Cut),
            AppearanceCopy => self.appearance.command(self.editor, Art::Copy),
            AppearancePaste => self.appearance.command(self.editor, Art::Paste),
            AppearanceDuplicate => self.appearance.command(self.editor, Art::Duplicate),
            AppearanceSelectAll => self.appearance.command(self.editor, Art::All),
            AppearanceRaise => self.appearance.command(self.editor, Art::Raise),
            AppearanceLower => self.appearance.command(self.editor, Art::Lower),
            AppearanceFront => self.appearance.command(self.editor, Art::Front),
            AppearanceBack => self.appearance.command(self.editor, Art::Back),
            Undo => self.editor.undo(),
            Redo => self.editor.redo(),
            Copy => self.editor.copy(),
            Cut => self.editor.cut(),
            Paste => self.editor.paste(),
            Duplicate => self.editor.duplicate(),
            SelectAll => {
                let circuit = &self.editor.session.circuit;
                if !circuit.components.is_empty() || !circuit.wires.is_empty() {
                    self.editor.select_all();
                }
            }
            AddCircuit => {
                self.finish_edit();
                *self.name_dialog = Some(NameDialog::new(false, ""));
            }
            ReturnParent => self.editor.leave_instance(),
            ToolSelect => self.editor.set_tool(Tool::Select),
            ToolPoke => self.editor.set_tool(Tool::Poke),
            ToolWire => self.editor.set_tool(Tool::Wire),
            ToolText => self.editor.set_tool(Tool::Place(Kind::Text)),
            ToolTunnel => self.editor.set_tool(Tool::Place(Kind::Tunnel)),
            ToolRotate => self.editor.rotate(),
            ToggleAppearance => {
                self.finish_edit();
                self.editor.session.context.appearance_mode =
                    !self.editor.session.context.appearance_mode;
            }
            Toggle => self
                .editor
                .simulation
                .actions
                .push(SimulationAction::ToggleEnabled),
            Step => self.editor.simulation.actions.push(SimulationAction::Step),
            Reset => self.editor.simulation.actions.push(SimulationAction::Reset),
            Tick => self.editor.simulation.actions.push(SimulationAction::Tick),
            AutomaticTicks => self
                .editor
                .simulation
                .actions
                .push(SimulationAction::ToggleTicks),
        }
    }
}

#[cfg(test)]
mod tests;
