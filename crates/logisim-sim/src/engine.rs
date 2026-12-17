//! Single-circuit engine responsibilities. Instance ownership stays at the crate boundary.
mod control;
mod schedule;
mod state;
pub(crate) use state::States;
#[cfg(test)]
mod tests;
mod view;
