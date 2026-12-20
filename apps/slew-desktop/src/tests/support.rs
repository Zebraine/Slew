pub(crate) use slew_app::test_support::{TIMEOUT, Temp, wait_until};

// Both crates build the synthetic Wasm fixture with their dev-only wat dependency.
#[path = "../../../../crates/slew-app/src/tests/support/plugins.rs"]
pub(crate) mod plugins;
