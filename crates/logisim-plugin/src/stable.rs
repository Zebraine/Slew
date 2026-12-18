use super::*;
#[cfg(test)]
mod tests;
use logisim_plugin_api::{
    Event, Signal, StableConfig, StableContract, StableEvaluation, StableOutputs, StateTransition,
    frame,
};

impl Plugin {
    /// Query in a disposable VM before constructing a distinct execution VM.
    /// None is an explicit opt-out,
    /// while malformed declarations/traps are errors, never silent fallbacks.
    pub fn instantiate_stable(&self, component: &Component) -> Result<Option<StableInstance>> {
        #[cfg(feature = "plugin-metrics")]
        let _span = metrics::timer("instantiate_stable");
        self.stable_binding(component)?
            .map(|b| b.instantiate())
            .transpose()
    }
    pub(super) fn stable_binding(
        &self,
        component: &Component,
    ) -> Result<Option<Arc<StableBinding>>> {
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
        let Some(contract) = contract else {
            return Ok(None);
        };
        contract.validate(&component.tool)?;
        Ok(Some(Arc::new(StableBinding {
            plugin: self.clone(),
            component: component.clone(),
            contract,
        })))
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
    pub fn outputs(&mut self, inputs: &[Signal], state: &[u8]) -> Result<StableOutputs> {
        let mut run = || {
            timed!("validate", self.validate(inputs, state))?;
            if self.instance.frame.is_some() {
                let frame::Output::Outputs(update) =
                    self.instance
                        .call_frame(frame::Operation::Outputs, inputs, state)?
                else {
                    return Err("Plugin did not return stable-state outputs.".into());
                };
                timed!(
                    "validate",
                    self.binding.component.tool.validate_stable_outputs(&update)
                )?;
                return Ok(update);
            }
            let request = timed!("request_copy", self.request(inputs, state));
            let Response::StableOutputs(update) =
                self.instance.call(&Request::StableOutputs(request))?
            else {
                return Err("Plugin did not return stable-state outputs.".into());
            };
            timed!(
                "validate",
                self.binding.component.tool.validate_stable_outputs(&update)
            )?;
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
                        .call_frame(frame::Operation::Transition, inputs, state)?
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
        previous: Option<&Arc<logisim_plugin_api::raster::Image>>,
    ) -> Result<Option<Arc<logisim_plugin_api::raster::Image>>> {
        if let Some(fault) = &self.fault {
            return Err(fault.clone());
        }
        let result = self
            .instance
            .raster(&self.binding.component, state, previous);
        self.finish(result)
    }
}
