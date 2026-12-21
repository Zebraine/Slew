use slew_sim::PluginAudioEvent;

/// Receives ordered plugin commands on the simulation worker, independently
/// of snapshot delivery. The worker drops the sink when it shuts down.
pub trait AudioSink {
    fn push(&mut self, event: PluginAudioEvent);
    /// Silence all voices and discard any queued notes.
    fn clear(&mut self);
}

pub(crate) struct Silent;

impl AudioSink for Silent {
    fn push(&mut self, _: PluginAudioEvent) {}
    fn clear(&mut self) {}
}

impl Default for Box<dyn AudioSink> {
    fn default() -> Self {
        Box::new(Silent)
    }
}
