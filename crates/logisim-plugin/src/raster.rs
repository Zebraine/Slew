//! Independently negotiated raster transport. Guest memory is copied before another call.
use super::*;
use logisim_plugin_api::raster;
#[cfg(test)]
mod tests;
impl Instance {
    /// Pure state rendering. The caller invalidates previous on reset/config changes.
    pub fn raster(
        &mut self,
        component: &Component,
        state: &[u8],
        previous: Option<&Arc<raster::Image>>,
    ) -> Result<Option<Arc<raster::Image>>> {
        let Some(api) = self.raster.clone() else {
            return Ok(None);
        };
        let revision = previous.map(|i| i.revision);
        let mut request = Vec::new();
        raster::write_request(&mut request, revision, state)?;
        let bytes = api.call(self, &request, raster::MAX_RESPONSE)?;
        match raster::read_output(bytes, revision)? {
            raster::Output::None => Ok(None),
            raster::Output::Unchanged(_) => Ok(previous.cloned()),
            raster::Output::Image(image) => {
                image.validate_tool(&component.tool)?;
                if let Some(old) = previous {
                    if **old == image {
                        return Ok(Some(Arc::clone(old)));
                    }
                    if old.revision == image.revision {
                        return Err("Plugin raster reused a revision for different pixels.".into());
                    }
                }
                Ok(Some(Arc::new(image)))
            }
        }
    }
}
