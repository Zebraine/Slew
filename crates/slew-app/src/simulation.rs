//! Desktop adapters: commands and presentation never own circuit semantics.
mod commands;
mod host;
#[cfg(test)]
mod tests;
use slew_editor::simulation::values;
mod view;
pub(crate) mod worker;

pub use commands::apply_project;
pub(crate) use host::Host;
#[cfg(any(test, feature = "test-support"))]
pub use view::present_project;
