//! Independently negotiated raster transport. Guest memory is copied before another call.
use super::*;
use slew_plugin_api::raster;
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
        let bytes = api.call(
            self,
            raster::request_len(state)?,
            |request| raster::write_request_into(request, revision, state),
            raster::MAX_RESPONSE,
        )?;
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
