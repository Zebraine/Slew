//! Explicit stimuli and propagation boundaries for a single headless session.
use super::{Runtime, Scope, target::Identity};
use crate::{Error, Result, project::reference::Reference};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::plugin::api::interaction::{InputEvent, Keyboard};
use slew_core::{AgentIdKind, Bit, Id, Kind, Project, Value as Signal};

#[derive(Clone, Copy)]
pub(crate) enum Input {
    Known(u32),
    Unknown,
}

pub(crate) enum Action {
    SetInput(Identity, Input),
    TriggerResetPulse(Identity),
    Plugin {
        target: Reference,
        action: String,
        argument: String,
    },
    Settle,
    Step,
    Tick,
    Reset,
    SetEnabled(bool),
}

fn keyboard_argument(argument: &str, binding: &Keyboard) -> Result<String> {
    let invalid = |e| {
        Error::new(
            "invalid_argument",
            format!("Invalid keyboard InputEvent: {e}"),
        )
    };
    let value = crate::io::parse_json(argument.as_bytes()).map_err(invalid)?;
    let event = InputEvent::deserialize(&value).map_err(invalid)?;
    // Serde also accepts unit enums as objects, but the wire format requires string keys.
    if value != json!(event) {
        return Err(Error::new(
            "invalid_argument",
            "Expected an InputEvent JSON object with string key names.",
        ));
    }
    event
        .validate_for(binding)
        .map_err(|message| Error::new("invalid_argument", message))?;
    Ok(event.argument())
}

impl Runtime {
    pub(super) fn require_ready(&self) -> Result<()> {
        if let Some(reason) = &self.progress.fault {
            let mut e = Error::new("invalid_state", &reason.message);
            self.attach_progress(&mut e.details);
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn step_pending(&mut self) -> bool {
        if self.sim.is_settled() {
            return false;
        }
        self.changed();
        let outcome = self.progress.capture(self.sim.step_batch_report());
        self.finish_propagation(outcome);
        self.record();
        true
    }

    pub(super) fn settle_pending(&mut self) -> bool {
        let changed = self.propagate_pending();
        if changed {
            self.record();
        }
        changed
    }

    pub(super) fn propagate_pending(&mut self) -> bool {
        if self.sim.pending_count() == 0 {
            return false;
        }
        self.changed();
        self.propagate();
        true
    }

    pub(super) fn require_settled(&self) -> Result<()> {
        self.require_ready()?;
        let pending = self.sim.pending_count();
        if pending != 0 {
            let mut error = Error::new("not_settled", "Settle pending propagation before ticking.");
            error.details["pending_count"] = pending.into();
            return Err(error);
        }
        Ok(())
    }

    /// Shared by tick and run. The caller checks for clocks and a settled boundary.
    pub(super) fn advance_tick(&mut self) -> std::result::Result<(), slew_sim::stable::Error> {
        self.sim.tick();
        if self.sim.pending_count() != 0 {
            self.progress.capture(self.sim.settle_report())?;
        }
        Ok(())
    }

    pub(super) fn reset_runtime(&mut self) -> Result<()> {
        self.changed();
        self.sim.reset();
        self.step_origin = 0;
        self.initialize();
        // Initialization itself propagates. Start the user-visible counter at the settled reset boundary.
        if self.progress.fault.is_none() {
            self.step_origin = self.sim.steps();
        }
        self.reset_capture();
        self.account()
    }

    pub(super) fn set_input(&mut self, project: &Project, id: Id, input: Input) -> Result<bool> {
        let component = project
            .circuit(self.root())
            .expect("selected circuit")
            .circuit
            .component(id)
            .filter(|c| {
                matches!(
                    c.kind,
                    Kind::Pin | Kind::Button | Kind::Switch | Kind::DipSwitch
                )
            })
            .ok_or_else(|| {
                Error::new(
                    "invalid_input",
                    "Expected a root input Pin, Button, Switch or DipSwitch.",
                )
            })?;
        let current = self
            .sim
            .input(id)
            .ok_or_else(|| Error::new("invalid_input", "This component is not an input."))?;
        let width = current.width();
        let target = match input {
            Input::Known(n) if width == 32 || n < (1u32 << width) => Signal::known(width, n),
            Input::Known(_) => {
                return Err(Error::new(
                    "invalid_input",
                    format!("Value exceeds {width}-bit input."),
                ));
            }
            Input::Unknown if component.kind == Kind::Pin && component.pin.three_state => {
                Signal::filled(width, Bit::Unknown)
            }
            Input::Unknown => {
                return Err(Error::new(
                    "invalid_input",
                    "Unknown requires a three-state input Pin.",
                ));
            }
        };
        if target != current {
            self.changed();
            match input {
                Input::Known(n) => self.sim.set_input(id, n),
                Input::Unknown => self.sim.set_input_unknown_at(&[], id),
            }
        }
        let propagated = self.sim.enabled() && self.propagate_pending();
        if target != current || propagated {
            self.record();
        }
        Ok(target != current || propagated)
    }

    pub(super) fn trigger_reset_pulse(
        &mut self,
        scope: &Scope<'_>,
        target: &Identity,
    ) -> Result<()> {
        let c = scope.component(target)?;
        if c.kind != Kind::ResetPulse || !self.sim.trigger_reset_pulse(&scope.path, c.id) {
            return Err(Error::new(
                "invalid_target",
                "Expected a Reset Pulse in the selected instance.",
            ));
        }
        self.changed();
        self.propagate_pending();
        self.record();
        Ok(())
    }

    pub(super) fn plugin_action(
        &mut self,
        project: &Project,
        target: Reference,
        action: String,
        argument: String,
    ) -> Result<bool> {
        let invalid_target = || {
            Error::new(
                "invalid_plugin_target",
                "Expected a plugin component in the root circuit.",
            )
        };
        let (_, id) = target
            .resolve(project, AgentIdKind::Component, Some(self.root()))
            .map_err(|_| invalid_target())?;
        let definition = project
            .circuit(self.root())
            .expect("selected circuit")
            .circuit
            .component(id)
            .filter(|c| c.kind == Kind::Plugin)
            .and_then(|c| c.plugin.as_ref())
            .ok_or_else(invalid_target)?;
        let declared = definition
            .tool
            .actions
            .iter()
            .find(|a| a.id == action)
            .ok_or_else(|| {
                Error::new("invalid_action", "The tool does not declare this action.")
            })?;
        let invalid_argument = |message: String| {
            let mut e = Error::new("invalid_argument", message);
            e.details["field_path"] = "argument".into();
            self.attach_status(&mut e.details);
            e
        };
        if argument.len() > 1024 {
            return Err(invalid_argument(
                "Action arguments must fit in 1024 UTF-8 bytes.".into(),
            ));
        }
        if declared.argument.is_none() && !argument.is_empty() {
            return Err(invalid_argument(
                "This action accepts only an empty argument.".into(),
            ));
        }
        if let Some(validator) = self
            .template
            .registry
            .catalog_meta(definition)
            .and_then(|tool| tool.actions.iter().find(|a| a.action_id == action))
            .and_then(|a| a.validator.as_ref())
        {
            validator
                .validate_argument(&argument)
                .map_err(invalid_argument)?;
        }
        // An unavailable module has a saved tool definition, but no executable instance.
        let root = self.sim.view(&[]).ok_or_else(invalid_target)?;
        if let Some((_, reason)) = root.plugin_errors().find(|(component, _)| *component == id) {
            let mut error = Error::new("plugin_error", reason);
            self.attach_progress(&mut error.details);
            self.attach_recovery(&mut error.details);
            error.details["fault"] = json!(super::RuntimeFault::plugin(vec![], id, reason));
            self.attach_fault_capture(&mut error.details);
            return Err(error);
        }
        let argument = if let Some(binding) = self
            .template
            .registry
            .keyboard(definition)
            .filter(|binding| binding.action == action)
        {
            keyboard_argument(&argument, binding).map_err(|e| invalid_argument(e.message))?
        } else {
            argument
        };

        let changed = self.sim.plugin_action(&[], id, action, argument);
        self.check_execution();
        let propagate = self.sim.enabled() && (changed || self.sim.pending_count() != 0);
        if changed || propagate || self.progress.fault.is_some() {
            self.changed();
        }
        if propagate {
            self.propagate();
        }
        if changed || propagate || self.progress.fault.is_some() {
            self.record();
        }
        if let Some(reason) = self.sim.runtime_plugin_failure() {
            let mut error = Error::new("plugin_error", reason);
            self.account()?;
            self.attach_progress(&mut error.details);
            self.attach_recovery(&mut error.details);
            return Err(error);
        }
        Ok(changed || propagate)
    }

    pub(super) fn control(
        &mut self,
        project: &Project,
        session: &str,
        action: Action,
        scope: &Scope<'_>,
    ) -> Result<Value> {
        // Reset is an explicit recovery path. A propagation limit can also be retried by resuming.
        match action {
            Action::Reset | Action::SetEnabled(false) => {}
            Action::Tick => self.require_settled()?,
            Action::SetEnabled(true) if self.sim.limited() => {}
            _ => self.require_ready()?,
        }

        if self.progress.fault.is_none() {
            self.progress = Default::default();
        }
        let triggering = matches!(action, Action::TriggerResetPulse(_));
        let pausing = matches!(action, Action::SetEnabled(false));
        let mut reason = None;
        let mut before_reset = None;
        let (name, changed) = match action {
            Action::TriggerResetPulse(target) => {
                self.trigger_reset_pulse(scope, &target)?;
                ("trigger_reset_pulse", true)
            }
            Action::Plugin {
                target,
                action,
                argument,
            } => (
                "plugin_action",
                self.plugin_action(project, target, action, argument)?,
            ),
            Action::SetInput(target, input) => (
                "set_input",
                self.set_input(
                    project,
                    target.input_id(&Scope::root(project, &self.sim))?,
                    input,
                )?,
            ),
            Action::Settle => ("settle", self.settle_pending()),
            Action::Step => ("step", self.step_pending()),
            Action::Tick => {
                if self.sim.has_clock_source() {
                    self.changed();
                    let outcome = self.advance_tick();
                    self.finish_propagation(outcome);
                    self.record();
                    ("tick", true)
                } else {
                    reason = Some("no_clocks");
                    ("tick", false)
                }
            }
            Action::Reset => {
                before_reset = Some(self.state(project, session));
                self.reset_runtime()?;
                ("reset", true)
            }
            Action::SetEnabled(enabled) => {
                let toggled = enabled != self.sim.enabled();
                if toggled {
                    self.changed();
                    self.sim.set_enabled(enabled);
                    if enabled {
                        self.progress = Default::default();
                    }
                }
                let propagated = enabled && self.settle_pending();
                ("set_enabled", toggled || propagated)
            }
        };
        self.account()?;
        let hits = self.take_hits();
        let mut state = if triggering {
            self.full_state(project, session, scope)
        } else {
            self.state(project, session)
        };
        let changed = before_reset.map_or(changed, |old| old != state);
        self.attach_capture(&mut state);
        if !pausing && let Err(mut error) = self.require_ready() {
            error.details["state"] = state;
            return Err(error);
        }
        let mut result =
            json!({"session_id":session, "action":name, "changed":changed, "state":state});
        self.attach_status(&mut result);
        result["breakpoint_hits"] = super::breakpoint_hits(&hits);
        result["stop_reason"] = if hits.is_empty() {
            Value::Null
        } else {
            "breakpoint".into()
        };
        if let Some(reason) = reason {
            result["reason"] = reason.into();
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slew_core::plugin::api::interaction::Key;

    #[test]
    fn keyboard_arguments_are_canonical_and_limited_to_the_declared_keys() {
        let binding = Keyboard {
            tool: "pad".into(),
            action: "input".into(),
            keys: vec![Key::A],
            text: false,
        };
        let press = r#"{ "pressed":true, "key":"A", "type":"key" }"#;
        assert_eq!(
            keyboard_argument(press, &binding).unwrap(),
            InputEvent::Key {
                key: Key::A,
                pressed: true
            }
            .argument()
        );
        for pressed in [true, false] {
            let event = InputEvent::Key {
                key: Key::B,
                pressed,
            };
            assert_eq!(
                keyboard_argument(&event.argument(), &binding)
                    .unwrap_err()
                    .code,
                "invalid_argument"
            );
        }
    }
}
