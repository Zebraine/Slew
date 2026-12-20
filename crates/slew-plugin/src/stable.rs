use super::*;
#[cfg(test)]
mod tests;
use slew_plugin_api::{
    Event, Signal, StableConfig, StableContract, StableEvaluation, StableOutputs, StateTransition,
    audio, frame,
};

impl Plugin {
    /// Query in a disposable VM before constructing a distinct execution VM.
    pub fn instantiate_stable(&self, component: &Component) -> Result<StableInstance> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("instantiate_stable");
        self.stable_binding(component)?.instantiate()
    }
    pub fn stable_binding(&self, component: &Component) -> Result<Arc<StableBinding>> {
        self.check_component(component)?;
        let mut query = self.instantiate(component)?;
        let response = timed!(
            "contract_query",
            query.call(&Request::StableContract(StableConfig {
                tool: component.tool.id.clone(),
                properties: component.properties.clone(),
            }))
        )?;
        drop(query);
        let Response::StableContract(contract) = response else {
            return Err("Plugin did not return a stable-state contract.".into());
        };
        contract.validate(&component.tool)?;
        Ok(Arc::new(StableBinding {
            plugin: self.clone(),
            component: component.clone(),
            contract,
        }))
    }
}

/// An immutable validated ABI contract tied to its exact module and component.
pub struct StableBinding {
    plugin: Plugin,
    component: Component,
    contract: StableContract,
}
impl StableBinding {
    pub fn contract(&self) -> &StableContract {
        &self.contract
    }
    pub fn instantiate(self: &Arc<Self>) -> Result<StableInstance> {
        let mut instance = self.plugin.instantiate(&self.component)?;
        instance.bind_frame(&self.component)?;
        Ok(StableInstance {
            binding: self.clone(),
            instance,
            fault: None,
        })
    }
}

/// Each instance has a private execution VM. Faults persist until reset.
pub struct StableInstance {
    binding: Arc<StableBinding>,
    instance: Instance,
    fault: Option<String>,
}
impl StableInstance {
    /// Whether this VM negotiated the optional direct linear-memory transport.
    pub fn uses_linear_memory(&self) -> bool {
        self.instance.frame.is_some()
    }
    pub fn contract(&self) -> &StableContract {
        &self.binding.contract
    }
    pub fn reset(&mut self, inputs: &[Signal]) -> Result<Update> {
        let result = (|| {
            #[cfg(feature = "plugin-metrics")]
            metrics::count("stable_reset_vm");
            self.instance = self.binding.plugin.instantiate(&self.binding.component)?;
            self.instance.bind_frame(&self.binding.component)?;
            let update = self.instance.evaluate(
                &self.binding.component,
                Evaluation {
                    tool: self.binding.component.tool.id.clone(),
                    properties: self.binding.component.properties.clone(),
                    inputs: inputs.to_vec(),
                    state: vec![],
                    event: Event::Reset,
                },
            )?;
            self.binding.contract.validate_state(&update.state)?;
            Ok(update)
        })();
        self.fault = None;
        self.finish(result)
    }
    /// Apply an explicit action to the same state used by Stable phases.
    pub fn action(
        &mut self,
        inputs: &[Signal],
        state: &[u8],
        id: String,
        argument: String,
    ) -> Result<Update> {
        let result = (|| {
            self.validate(inputs, state)?;
            let component = &self.binding.component;
            let update = self.instance.evaluate(
                component,
                Evaluation {
                    tool: component.tool.id.clone(),
                    properties: component.properties.clone(),
                    inputs: inputs.to_vec(),
                    state: state.to_vec(),
                    event: Event::Action { id, argument },
                },
            )?;
            self.binding.contract.validate_state(&update.state)?;
            Ok(update)
        })();
        self.finish(result)
    }
    pub fn outputs(&mut self, inputs: &[Signal], state: &[u8]) -> Result<StableOutputs> {
        self.evaluate_outputs(inputs, state, false)
    }
    /// Suppress guest drawing when negotiated. Legacy frames and JSON still
    /// undergo full validation before their graphics are discarded.
    pub fn outputs_headless(&mut self, inputs: &[Signal], state: &[u8]) -> Result<StableOutputs> {
        self.evaluate_outputs(inputs, state, true)
    }
    fn evaluate_outputs(
        &mut self,
        inputs: &[Signal],
        state: &[u8],
        headless: bool,
    ) -> Result<StableOutputs> {
        let mut run = || {
            timed!("validate", self.validate(inputs, state))?;
            let mut update = if self.instance.frame.is_some() {
                let flags = if headless && self.binding.contract.no_graphics {
                    frame::REQUEST_NO_GRAPHICS
                } else {
                    0
                };
                let frame::Output::Outputs(update) =
                    self.instance
                        .call_frame(frame::Operation::Outputs, flags, inputs, state)?
                else {
                    return Err("Plugin did not return stable-state outputs.".into());
                };
                if flags != 0 && !update.graphics.is_empty() {
                    return Err("Plugin returned graphics for a no_graphics request.".into());
                }
                update
            } else {
                let request = timed!("request_copy", self.request(inputs, state));
                let Response::StableOutputs(update) =
                    self.instance.call(&Request::StableOutputs(request))?
                else {
                    return Err("Plugin did not return stable-state outputs.".into());
                };
                update
            };
            timed!(
                "validate",
                self.binding.component.tool.validate_stable_outputs(&update)
            )?;
            if headless {
                update.graphics = Vec::new();
            }
            Ok(update)
        };
        #[cfg(feature = "plugin-metrics")]
        let result = metrics::operation(
            metrics::Operation::Outputs,
            inputs.len(),
            state.len(),
            || {
                let result = run();
                if let Ok(result) = &result {
                    metrics::on_call(|c| c.output_signals += result.outputs.len());
                }
                result
            },
        );
        #[cfg(not(feature = "plugin-metrics"))]
        let result = run();
        self.finish(result)
    }
    pub fn sample(&mut self, inputs: &[Signal], state: &[u8]) -> Result<Vec<u8>> {
        self.transition(inputs, state).map(|next| next.state)
    }
    /// Sample without committing and validate the explicit transition promises.
    pub fn transition(&mut self, inputs: &[Signal], state: &[u8]) -> Result<StateTransition> {
        let mut run = || {
            timed!("validate", self.validate(inputs, state))?;
            if self.binding.contract.state_inputs.is_none() {
                return Ok(StateTransition {
                    state: vec![],
                    outputs_changed: false,
                    fixed_point: true,
                });
            }
            if self.instance.frame.is_some() {
                let frame::Output::Transition(next) =
                    self.instance
                        .call_frame(frame::Operation::Transition, 0, inputs, state)?
                else {
                    return Err("Plugin did not return a stable-state transition.".into());
                };
                timed!(
                    "validate",
                    self.binding.contract.validate_state(&next.state)
                )?;
                return Ok(next);
            }
            let request = timed!("request_copy", self.request(inputs, state));
            let Response::StableTransition(next) =
                self.instance.call(&Request::StableTransition(request))?
            else {
                return Err("Plugin did not return a stable-state transition.".into());
            };
            timed!(
                "validate",
                self.binding.contract.validate_state(&next.state)
            )?;
            Ok(next)
        };
        #[cfg(feature = "plugin-metrics")]
        let result = metrics::operation(
            metrics::Operation::Transition,
            inputs.len(),
            state.len(),
            || {
                let result = run();
                if let Ok(result) = &result {
                    metrics::on_call(|c| c.returned_state_bytes += result.state.len());
                }
                result
            },
        );
        #[cfg(not(feature = "plugin-metrics"))]
        let result = run();
        self.finish(result)
    }
    fn validate(&self, inputs: &[Signal], state: &[u8]) -> Result<()> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        self.binding.contract.validate_state(state)?;
        self.binding.component.tool.validate_stable_values(
            &self.binding.component.tool.id,
            &self.binding.component.properties,
            inputs,
            state,
        )
    }
    fn request(&self, inputs: &[Signal], state: &[u8]) -> StableEvaluation {
        StableEvaluation {
            tool: self.binding.component.tool.id.clone(),
            properties: self.binding.component.properties.clone(),
            inputs: inputs.to_vec(),
            state: state.to_vec(),
        }
    }
    fn finish<T>(&mut self, result: Result<T>) -> Result<T> {
        if let Err(error) = &result {
            self.fault = Some(error.clone());
        }
        result
    }
}

impl StableInstance {
    pub fn raster(
        &mut self,
        state: &[u8],
        previous: Option<&Arc<slew_plugin_api::raster::Image>>,
    ) -> Result<Option<Arc<slew_plugin_api::raster::Image>>> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let result = self
            .instance
            .raster(&self.binding.component, state, previous);
        self.finish(result)
    }
}

impl StableInstance {
    pub fn audio_output(
        &mut self,
        state: &[u8],
        previous_seq: u64,
    ) -> Result<Option<audio::Output>> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let result = self.instance.audio_output(state, previous_seq);
        self.finish(result)
    }

    pub fn drain_audio(
        &mut self,
        state: &[u8],
        previous_seq: u64,
    ) -> Result<Option<(u64, Vec<audio::Command>)>> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let result = self.instance.audio(state, previous_seq);
        self.finish(result)
    }
}
