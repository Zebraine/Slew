//! Audio commands derived from explicit plugin state, with no device access.
use super::*;
use logisim_plugin_api::audio;

impl Instance {
    /// Return only new commands. A missing extension or unchanged sequence is silent.
    pub fn audio(
        &mut self,
        state: &[u8],
        previous_seq: u64,
    ) -> Result<Option<(u64, Vec<audio::Command>)>> {
        match self.audio_output(state, previous_seq)? {
            Some(audio::Output::Events {
                latest_seq,
                commands,
            }) => Ok(Some((latest_seq, commands))),
            _ => Ok(None),
        }
    }

    /// Preserve v1's distinction between no extension, no audio and cursor reuse.
    pub fn audio_output(
        &mut self,
        state: &[u8],
        previous_seq: u64,
    ) -> Result<Option<audio::Output>> {
        let Some(api) = self.audio.clone() else {
            return Ok(None);
        };
        let mut request = Vec::new();
        audio::write_request(&mut request, previous_seq, state)?;
        let bytes = api.call(
            self,
            &request,
            audio::MAX_RESPONSE.max(audio::MAX_ERROR_RESPONSE),
        )?;
        audio::read_output(bytes, previous_seq).map(Some)
    }
}
