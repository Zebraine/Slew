//! Rust SDK for the versioned Wasm interface. Only the export macro needs an unsafe
//! attribute (symbol naming); memory buffers and parsing use safe Rust throughout.
pub mod audio;
pub mod frame;
pub mod raster;
pub mod stateless;
use api::{MAX_MESSAGE, Request, Response};
pub use slew_plugin_api as api;
use std::sync::Mutex;
static INPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUTPUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

pub fn buffer(length: u32) -> u32 {
    if length as usize > MAX_MESSAGE {
        return 0;
    }
    let mut input = INPUT.lock().expect("request buffer");
    input.resize(length as usize, 0);
    input.as_mut_ptr() as u32
}
pub fn call(length: u32, handler: fn(Request) -> Response) -> u64 {
    let request = {
        let input = INPUT.lock().expect("request buffer");
        input
            .get(..length as usize)
            .ok_or_else(|| "Invalid request length".into())
            .and_then(|bytes| serde_json::from_slice(bytes).map_err(|e| e.to_string()))
    };
    let response = match request {
        Ok(request) => handler(request),
        Err(e) => Response::Error(e),
    };
    let mut output = OUTPUT.lock().expect("response buffer");
    *output = serde_json::to_vec(&response).expect("serializable response");
    if output.len() > MAX_MESSAGE {
        *output = serde_json::to_vec(&Response::Error(
            "Plugin response exceeds message limit.".into(),
        ))
        .unwrap();
    }
    ((output.len() as u64) << 32) | u64::from(output.as_ptr() as u32)
}
pub fn presentation(value: api::presentation::Presentation) -> u64 {
    metadata(&value)
}
pub fn reconfiguration(value: api::reconfiguration::Policy) -> u64 {
    metadata(&value)
}
pub fn interaction(value: api::interaction::Interaction) -> u64 {
    metadata(&value)
}
pub fn catalog_meta(value: api::catalog_meta::CatalogMeta) -> u64 {
    metadata(&value)
}
pub fn wall_clock(value: api::wall_clock::WallClock) -> u64 {
    metadata(&value)
}
fn metadata(value: &impl serde::Serialize) -> u64 {
    let mut output = OUTPUT.lock().expect("response buffer");
    *output = serde_json::to_vec(value).expect("serializable metadata");
    if output.len() > MAX_MESSAGE {
        output.clear();
    }
    ((output.len() as u64) << 32) | u64::from(output.as_ptr() as u32)
}
/// Export current ABI entry points from a cdylib. The handler must not assume the Describe
/// instance is reused for simulation. Each component has independent module memory.
/// Each request has 10M units of Wasmtime fuel. Exhaustion discards the pending
/// transition and pauses simulation until reset.
/// Use `stable_with_flags = handler` instead of `stable = handler` to receive
/// a final `no_graphics: bool` argument for headless Stable output requests.
#[macro_export]
macro_rules! export_plugin {
    ($($body:tt)+) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_abi5() -> u32 { $crate::api::ABI_VERSION }
        $crate::export_plugin_body!($($body)+);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! export_plugin_body {
    ($handler:path, $($key:ident = $value:path),+) => {
        $crate::export_plugin_body!($handler);
        $($crate::export_plugin_body!(@extension $key, $value);)+
    };
    (@extension stable_with_flags, $stable:path) => {
        $crate::export_plugin_body!(@stable call_with_flags, $stable);
    };
    (@extension audio, $audio:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_audio_version() -> u32 { $crate::api::audio::VERSION }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_audio_config(length: u32) -> u32 { $crate::audio::configure(length) }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_audio_call(length: u32) -> u64 { $crate::audio::call(length, $audio) }
    };
    (@extension catalog_meta, $catalog:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_catalog_meta_version() -> u32 { $crate::api::catalog_meta::VERSION }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_catalog_meta() -> u64 { $crate::catalog_meta($catalog()) }
    };
    (@extension wall_clock, $clock:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_wall_clock_version() -> u32 { $crate::api::wall_clock::VERSION }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_wall_clock() -> u64 { $crate::wall_clock($clock()) }
    };
    (@extension raster, $raster:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_raster_version() -> u32 { $crate::api::raster::VERSION }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_raster_config(length: u32) -> u32 { $crate::raster::configure(length) }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_raster_call(length: u32) -> u64 { $crate::raster::call(length, $raster) }
    };
    (@extension interaction, $input:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_interaction_version() -> u32 { $crate::api::interaction::VERSION }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_interaction() -> u64 { $crate::interaction($input()) }
    };
    (@extension reconfiguration, $policy:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_reconfiguration_version() -> u32 {
            $crate::api::reconfiguration::VERSION
        }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_reconfiguration() -> u64 {
            $crate::reconfiguration($policy())
        }
    };
    (@extension presentation, $ui:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_ui_version() -> u32 {
            $crate::api::presentation::VERSION
        }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_ui() -> u64 {
            $crate::presentation($ui())
        }
    };
    (@extension stable, $stable:path) => {
        $crate::export_plugin_body!(@stable call, $stable);
    };
    (@stable $call:ident, $stable:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_frame_version() -> u32 {
            $crate::api::frame::VERSION
        }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_frame_config(length: u32) -> u32 {
            $crate::frame::configure(length)
        }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_frame_call(length: u32) -> u64 {
            $crate::frame::$call(length, $stable)
        }
    };
    ($handler:path) => {
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_buffer(length: u32) -> u32 {
            $crate::buffer(length)
        }
        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub extern "C" fn slew_call(length: u32) -> u64 {
            $crate::call(length, $handler)
        }
    };
}
