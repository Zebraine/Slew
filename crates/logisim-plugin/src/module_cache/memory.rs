use super::{Declaration, Key, Outcome, Plugin, Result};
use crate::Module;
use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex},
};

const MAX_ENTRIES: usize = 16;
const MAX_BYTES: usize = 64 * 1024 * 1024;

struct Entry {
    key: Key,
    module: wasmtime::Module,
    cost: usize,
}

#[derive(Default)]
struct State {
    entries: VecDeque<Entry>,
    pending: Vec<Key>,
}

impl State {
    fn insert(&mut self, key: Key, module: &wasmtime::Module) {
        // Count the mapped compilation image plus a source-sized allowance
        // for metadata. No source buffers, stores or instances are retained.
        let image = module.image_range();
        let cost = (image.end.addr() - image.start.addr()).saturating_add(key.len);
        if cost > MAX_BYTES {
            return;
        }
        let mut total = self.entries.iter().map(|e| e.cost).sum::<usize>();
        while self.entries.len() >= MAX_ENTRIES || total + cost > MAX_BYTES {
            total -= self.entries.pop_front().expect("nonempty cache").cost;
        }
        self.entries.push_back(Entry {
            key,
            module: module.clone(),
            cost,
        });
    }
}

/// Host-owned process cache of admitted immutable Wasmtime modules. Share one
/// across opens. Each load still creates a fresh VM and validates the manifest.
#[derive(Default)]
pub struct ModuleMemoryCache {
    state: Mutex<State>,
    ready: Condvar,
}

// Release the reservation even on failed admission or unwinding. Waiters
// retry a failed load independently; failures are never cache entries.
struct Pending<'a> {
    cache: &'a ModuleMemoryCache,
    key: Key,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.cache
            .state
            .lock()
            .unwrap()
            .pending
            .retain(|k| *k != self.key);
        self.cache.ready.notify_all();
    }
}

impl ModuleMemoryCache {
    pub(super) fn get_or_load(
        &self,
        key: Key,
        declaration: Declaration,
        load: impl FnOnce() -> Result<(Plugin, Outcome)>,
    ) -> Result<(Plugin, Outcome)> {
        let mut state = self.state.lock().unwrap();
        loop {
            if let Some(entry) = state.entries.iter().find(|e| e.key == key) {
                let module = Module::Wasmtime(entry.module.clone());
                drop(state);
                return Ok((Plugin::from_module(module, declaration)?, Outcome::RamHit));
            }
            if state.pending.len() < MAX_ENTRIES && !state.pending.contains(&key) {
                state.pending.push(key);
                break;
            }
            state = self.ready.wait(state).unwrap();
        }
        drop(state);
        let _pending = Pending { cache: self, key };
        let (plugin, outcome) = load()?;
        if let Module::Wasmtime(module) = &plugin.module {
            self.state.lock().unwrap().insert(key, module);
        }
        Ok((plugin, outcome))
    }
}
