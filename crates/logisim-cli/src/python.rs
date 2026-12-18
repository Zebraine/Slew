//! Export the standalone Python client and its public type signatures.
mod stubs;
use crate::{Result, Service, native};
use serde_json::Value;
use std::path::Path;

pub const SDK: &str = include_str!("../python/logisim_cli.py");

pub fn stubs() -> String {
    stubs::render()
}

pub fn write(service: &Service, output: &Path, text: &str) -> Result<Value> {
    native::write_new(&service.output_path(output, None)?, text.as_bytes())
}
