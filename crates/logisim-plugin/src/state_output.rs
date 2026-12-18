//! Common transport for independently negotiated state-only binary outputs.
use super::*;
use logisim_plugin_api::StableConfig;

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
        let export = format!("logisim_{name}_version");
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
                .get_typed_func(&mut *store, &format!("logisim_{name}_config"))
                .map_err(error)?,
            call: instance
                .get_typed_func(&mut *store, &format!("logisim_{name}_call"))
                .map_err(error)?,
        }))
    }

    /// Borrow the response only until the next mutable access to this VM.
    pub(super) fn call<'a>(
        self,
        vm: &'a mut Instance,
        request: &[u8],
        limit: usize,
    ) -> Result<&'a [u8]> {
        let len = vm.write_buffer(request)?;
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
    fn write_buffer(&mut self, bytes: &[u8]) -> Result<u32> {
        if bytes.len() > MAX_MESSAGE {
            return Err("Plugin request exceeds message limit.".into());
        }
        self.store.set_fuel(FUEL).map_err(error)?;
        let len = bytes.len() as u32;
        let offset = self.buffer.call(&mut self.store, len).map_err(error)?;
        self.memory
            .write(&mut self.store, offset as usize, bytes)
            .map_err(error)?;
        Ok(len)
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
            let len = self.write_buffer(&bytes)?;
            if api.configure.call(&mut self.store, len).map_err(error)? != 0 {
                return Err(format!("Plugin rejected {} configuration.", api.name));
            }
        }
        Ok(())
    }
}
