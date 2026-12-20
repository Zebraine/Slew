//! Shell-independent workbench actions and foreground request collection.
use super::{
    Action, Dialog, Requests, WorkspaceLayout, WorkspaceState, Zoom, catalogue::Navigation,
    interaction::Modal,
};
use crate::{
    dialogs::{self, DialogState},
    menus::{Item, Trigger},
};
use slew_core::Id;
use slew_editor::{i18n, project::CircuitCommand};
use std::{collections::BTreeSet, mem};

/// Take one batch for the desktop session, preserving order within each queue.
pub fn drain_requests(
    model: &mut WorkspaceState,
    panels: &mut DialogState,
    pending_dialogs: &mut Vec<Dialog>,
    cancel_load: &mut bool,
) -> Requests {
    Requests {
        cancel_load: mem::take(cancel_load),
        files: mem::take(&mut model.file_actions),
        simulation: mem::take(&mut model.editor.simulation.actions),
        dialogs: mem::take(pending_dialogs),
        analysis: panels.take_analysis(),
        responses: mem::take(&mut panels.responses),
        preferences: mem::take(&mut panels.preferences),
    }
}

/// Borrowed state for one action. Layout and navigation belong to the view.
pub struct ActionContext<'a> {
    pub model: &'a mut WorkspaceState,
    pub layout: &'a mut WorkspaceLayout,
    pub navigation: &'a mut Navigation,
    pub modal: &'a mut Option<Modal>,
    pub collapsed: &'a mut BTreeSet<usize>,
    pub host_blocked: bool,
    pub loading: bool,
    pub cancel_load: &'a mut bool,
}

/// Work left to the shell after updating shared state.
#[must_use]
pub enum ActionEffect {
    Ignored,
    CancelLoad,
    OpenPopup {
        trigger: Option<Trigger>,
        items: Vec<Item>,
    },
    ActivateMenuRow {
        depth: usize,
        index: usize,
    },
    PanelEvent(dialogs::Event),
    OpenDialog(Dialog),
    CloseOverlay,
    AcceptModal,
    ShowModal(Modal),
    FocusModal,
    RenameCircuit(Id),
    MinimizeWindow,
    MaximizeWindow,
    Zoom(Zoom),
    RevealIssues,
    Applied {
        clipboard: Option<String>,
        modal: Option<Modal>,
    },
}

impl Action {
    /// Sidebar state changes only invalidate the view. Shells can skip
    /// notifying canvas model observers for these actions.
    pub fn sidebar_only(&self) -> bool {
        matches!(
            self,
            Self::Section(_) | Self::Tab(_) | Self::Clear | Self::Group(_) | Self::Issues
        )
    }
}

impl ActionEffect {
    /// Menu interactions need the existing popup stack until the shell has
    /// resolved their anchor or activated the selected row.
    pub fn dismisses_popup(&self) -> bool {
        !matches!(
            self,
            Self::Ignored
                | Self::CancelLoad
                | Self::OpenPopup { .. }
                | Self::ActivateMenuRow { .. }
        )
    }
}

/// Route one action before touching native widgets, focus or the clipboard.
pub fn dispatch_action(ctx: ActionContext<'_>, action: Action) -> ActionEffect {
    use ActionEffect as Effect;
    if ctx.host_blocked {
        return Effect::Ignored;
    }
    let applied = Effect::Applied {
        clipboard: None,
        modal: None,
    };
    match action {
        Action::CancelLoad => {
            *ctx.cancel_load = ctx.loading;
            Effect::CancelLoad
        }
        Action::Popup(items) => Effect::OpenPopup {
            trigger: None,
            items,
        },
        Action::Menu(trigger, items) => Effect::OpenPopup {
            trigger: Some(trigger),
            items,
        },
        Action::MenuRow(depth, index) => Effect::ActivateMenuRow { depth, index },
        Action::Panel(event) => Effect::PanelEvent(event),
        Action::Dialog(dialog) => Effect::OpenDialog(dialog),
        Action::Close => Effect::CloseOverlay,
        Action::Accept => Effect::AcceptModal,
        Action::About => Effect::ShowModal(Modal::About),
        Action::PickColor(slot, bytes) => {
            Effect::ShowModal(Modal::Color(slot, bytes.clone(), bytes))
        }
        Action::Rate(rate) if matches!(ctx.modal, Some(Modal::Rate(_))) => {
            *ctx.modal = Some(Modal::Rate(rate.get().to_string()));
            Effect::FocusModal
        }
        Action::CustomRate => {
            Effect::ShowModal(Modal::Rate(ctx.model.settings.tick_hz.get().to_string()))
        }
        Action::Section(n) => {
            if !ctx.collapsed.remove(&n) {
                ctx.collapsed.insert(n);
            }
            applied
        }
        Action::Issues => {
            ctx.collapsed.remove(&4);
            Effect::RevealIssues
        }
        Action::Generate | Action::Revert => {
            Effect::ShowModal(Modal::Package(matches!(action, Action::Generate)))
        }
        Action::Minimize => Effect::MinimizeWindow,
        Action::Maximize => Effect::MaximizeWindow,
        Action::Zoom(z) => Effect::Zoom(z),
        Action::Project(id, CircuitCommand::Rename) => Effect::RenameCircuit(id),
        Action::Tab(tab) => {
            ctx.layout.tab = tab;
            ctx.navigation.focused = None;
            applied
        }
        Action::Clear => {
            ctx.navigation.set_query(ctx.layout.tab, String::new());
            applied
        }
        Action::Group(key) => {
            ctx.navigation.toggle(key);
            applied
        }
        action => {
            let model = ctx.model;
            i18n::with_language(model.settings.language, || {
                let modal = model.apply_action(action);
                let clipboard = model
                    .editor
                    .take_clipboard()
                    .or_else(|| model.appearance.take_clipboard())
                    .map(str::to_owned);
                Effect::Applied { clipboard, modal }
            })
        }
    }
}

#[cfg(test)]
mod tests;
