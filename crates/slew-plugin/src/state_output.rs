//! Common transport for independently negotiated state-only binary outputs.
use super::*;
use slew_plugin_api::StableConfig;

#[derive(Clone)]
pub(super) struct StateOutput {
    name: &'static str,
    configure: TypedFunc<u32, u32>,
    call: TypedFunc<u32, u64>,
}
impl StateOutput {
    pub(super) fn load(
        instance: &backend::Instance,
        store: &mut Store,
        name: &'static str,
        supported: u32,
    ) -> Result<Option<Self>> {
        let export = format!("slew_{name}_version");
        if instance.get_export(&mut *store, &export).is_none() {
            return Ok(None);
        }
        let version = instance
            .get_typed_func::<(), u32>(&mut *store, &export)
            .map_err(error)?;
        if version.call(&mut *store, ()).map_err(error)? != supported {
            return Ok(None);
        }
        Ok(Some(Self {
            name,
            configure: instance
                .get_typed_func(&mut *store, &format!("slew_{name}_config"))
                .map_err(error)?,
            call: instance
                .get_typed_func(&mut *store, &format!("slew_{name}_call"))
                .map_err(error)?,
        }))
    }

    /// Borrow the response only until the next mutable access to this VM.
    pub(super) fn call(
        self,
        vm: &mut Instance,
        length: usize,
        encode: impl FnOnce(&mut [u8]) -> Result<()>,
        limit: usize,
    ) -> Result<&[u8]> {
        // slew_buffer can relocate memory. End the borrow before dispatch,
        // which can also grow memory or replace the request with a response.
        encode(vm.request_buffer(length)?)?;
        let len = length as u32;
        let packed = self.call.call(&mut vm.store, len).map_err(error)?;
        let length = (packed >> 32) as usize;
        if length > limit {
            return Err(format!("Plugin {} exceeds message limit.", self.name));
        }
        let start = packed as u32 as usize;
        vm.memory
            .data(&vm.store)
            .get(start..)
            .and_then(|data| data.get(..length))
            .ok_or_else(|| format!("Invalid plugin {} range.", self.name))
    }
}

impl Instance {
    fn request_buffer(&mut self, length: usize) -> Result<&mut [u8]> {
        if length > MAX_MESSAGE {
            return Err("Plugin request exceeds message limit.".into());
        }
        self.store.set_fuel(FUEL).map_err(error)?;
        let offset = self
            .buffer
            .call(&mut self.store, length as u32)
            .map_err(error)?;
        self.memory
            .data_mut(&mut self.store)
            .get_mut(offset as usize..)
            .and_then(|data| data.get_mut(..length))
            .ok_or_else(|| "Invalid plugin input range.".into())
    }

    pub(super) fn bind_outputs(&mut self, component: &Component) -> Result<()> {
        if self.raster.is_none() && self.audio.is_none() {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&StableConfig {
            tool: component.tool.id.clone(),
            properties: component.properties.clone(),
        })
        .map_err(error)?;
        for api in [self.raster.clone(), self.audio.clone()]
            .into_iter()
            .flatten()
        {
            self.request_buffer(bytes.len())?.copy_from_slice(&bytes);
            if api
                .configure
                .call(&mut self.store, bytes.len() as u32)
                .map_err(error)?
                != 0
            {
                return Err(format!("Plugin rejected {} configuration.", api.name));
            }
        }
        Ok(())
    }
}
