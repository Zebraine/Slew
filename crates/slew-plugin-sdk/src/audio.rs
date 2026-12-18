//! Pure, bounded audio callback using explicit state and a previous command sequence.
use crate::{INPUT, OUTPUT, api};
use api::{StableConfig, audio};
use std::sync::Mutex;
static CONFIG: Mutex<Option<StableConfig>> = Mutex::new(None);
pub type Handler = fn(&StableConfig, u64, &[u8]) -> Result<audio::Output, String>;
pub fn configure(length: u32) -> u32 {
    let input = INPUT.lock().expect("request buffer");
    let mut config = CONFIG.lock().expect("audio configuration");
    *config = input
        .get(..length as usize)
        .filter(|_| length as usize <= api::MAX_MESSAGE)
        .and_then(|bytes| serde_json::from_slice(bytes).ok());
    u32::from(config.is_none())
}
pub fn call(length: u32, handler: Handler) -> u64 {
    let result = (|| {
        let input = INPUT.lock().expect("request buffer");
        let (previous, state) = audio::read_request(
            input
                .get(..length as usize)
                .ok_or("Invalid audio request length.")?,
        )?;
        let config = CONFIG.lock().expect("audio configuration");
        handler(
            config.as_ref().ok_or("Audio instance is not configured.")?,
            previous,
            state,
        )
    })();
    let mut output = OUTPUT.lock().expect("response buffer");
    if let Err(error) = result.and_then(|r| audio::write_output(&mut output, &r)) {
        audio::write_error(&mut output, &error);
    }
    ((output.len() as u64) << 32) | u64::from(output.as_ptr() as u32)
}
