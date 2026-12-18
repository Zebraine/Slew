//! One admission counter per host. Cache entries share leases with their
//! consumers, so eviction never uncharges a still-live compilation.
use crate::{Error, Result, project::Cache};
use serde_json::json;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

pub(crate) const MIB: usize = 1 << 20;
pub(crate) const DEFAULT_LIMIT: usize = 512 * MIB;

#[derive(Clone, Copy)]
pub(crate) enum Category {
    Runtimes,
    Checkpoints,
    Batch,
    Vcd,
    Cache,
}
const CATEGORIES: [(Category, &str); 5] = [
    (Category::Runtimes, "runtimes"),
    (Category::Checkpoints, "checkpoints"),
    (Category::Batch, "batch"),
    (Category::Vcd, "vcd"),
    (Category::Cache, "cache"),
];

pub(crate) struct MemoryGovernor {
    limit: usize,
    used: AtomicUsize,
    categories: [AtomicUsize; 5],
    cache: Weak<Cache>,
}

impl MemoryGovernor {
    pub fn new(limit: usize, cache: Weak<Cache>) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: Default::default(),
            categories: Default::default(),
            cache,
        })
    }

    fn charge(&self, bytes: usize, category: Category) -> Result<()> {
        let reserve = || {
            self.used.try_update(Relaxed, Relaxed, |used| {
                used.checked_add(bytes).filter(|&n| n <= self.limit)
            })
        };
        if reserve().is_err() {
            if let Some(cache) = self.cache.upgrade() {
                cache.evict_unused();
            }
            if let Err(used) = reserve() {
                let mut error = Error::new("memory_limit", "Agent memory budget exceeded.");
                let breakdown: serde_json::Value = CATEGORIES
                    .iter()
                    .map(|&(kind, name)| {
                        (
                            name.to_owned(),
                            json!(self.categories[kind as usize].load(Relaxed)),
                        )
                    })
                    .collect();
                error.details = json!({"category":CATEGORIES[category as usize].1,"limit_bytes":self.limit,
                    "used_bytes":used,"requested_bytes":bytes,"breakdown":breakdown});
                return Err(error);
            }
        }
        self.categories[category as usize].fetch_add(bytes, Relaxed);
        Ok(())
    }

    pub fn try_reserve(self: &Arc<Self>, bytes: usize, category: Category) -> Result<MemoryLease> {
        self.charge(bytes, category)?;
        Ok(MemoryLease {
            governor: self.clone(),
            category,
            bytes,
        })
    }
}

pub(crate) struct MemoryLease {
    pub governor: Arc<MemoryGovernor>,
    category: Category,
    bytes: usize,
}

impl MemoryLease {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn resize(&mut self, new: usize) -> Result<()> {
        if new > self.bytes {
            self.governor.charge(new - self.bytes, self.category)?;
        } else if new < self.bytes {
            self.release(self.bytes - new);
        }
        self.bytes = new;
        Ok(())
    }
    fn release(&self, bytes: usize) {
        self.governor.categories[self.category as usize].fetch_sub(bytes, Relaxed);
        self.governor.used.fetch_sub(bytes, Relaxed);
    }
}

impl Drop for MemoryLease {
    fn drop(&mut self) {
        self.release(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eviction_cannot_uncharge_a_live_source_or_template() {
        use crate::{Request, Service};
        let mut service = Service::default().with_memory_limit_mib(1).unwrap();
        let memory = service.cache.memory.clone();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/agent/counter.lrs");
        let id = service.call(Request::ProjectOpen { path }).unwrap()["session_id"]
            .as_str()
            .unwrap()
            .to_owned();
        for tool in ["simulation_open", "simulation_checkpoint"] {
            service
                .call(Request::from_json(json!({"tool":tool,"arguments":{"session":id}})).unwrap())
                .unwrap();
        }
        let used = memory.used.load(Relaxed);
        let error = memory.try_reserve(MIB, Category::Batch).err().unwrap();
        assert_eq!(error.details["used_bytes"], used);
        for key in ["runtimes", "checkpoints", "cache"] {
            assert!(error.details["breakdown"][key].as_u64().unwrap() > 0);
        }
        service.call(Request::ProjectClose { session: id }).unwrap();
        assert!(memory.used.load(Relaxed) < used);
        drop(memory.try_reserve(MIB, Category::Batch).unwrap());
        assert_eq!(memory.used.load(Relaxed), 0);
    }

    #[test]
    fn resizing_is_atomic_and_unwinding_releases_all_categories() {
        let budget = MemoryGovernor::new(100, Weak::new());
        let mut live = budget.try_reserve(70, Category::Runtimes).unwrap();
        assert!(budget.try_reserve(usize::MAX, Category::Cache).is_err());
        let error = live.resize(101).unwrap_err();
        assert_eq!(error.code, "memory_limit");
        assert_eq!(error.details["requested_bytes"], 31);
        assert_eq!(live.bytes(), 70);
        live.resize(60).unwrap();
        let shared = budget.clone();
        assert!(
            std::thread::spawn(move || {
                let _lease = shared.try_reserve(40, Category::Batch).unwrap();
                panic!("worker aborted");
            })
            .join()
            .is_err()
        );
        assert_eq!(budget.used.load(Relaxed), 60);
        drop(live);
        assert_eq!(budget.used.load(Relaxed), 0);
        assert!(budget.categories.iter().all(|n| n.load(Relaxed) == 0));
    }
}
