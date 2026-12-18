//! File operations share this boundary with the asynchronous desktop service.
use slew_core::{Id, MemoryContents};
use slew_plugin::Registry;

pub(crate) trait Host {
    fn new_document(&mut self);
    fn set_plugins(&mut self, plugins: Registry);
    fn replace_memory(&mut self, path: &[Id], id: Id, contents: MemoryContents) -> bool;
}
