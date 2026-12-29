//! A snapshot owns dense values and shares immutable membership with other
//! snapshots of the same context. A local map supports standalone editors.
use super::{SignalTone, SignalView};
use std::{collections::HashMap, hash::Hash, sync::Arc};

pub trait SignalSource: Send + Sync {
    fn signal(&self, index: usize) -> &Arc<SignalView>;
    fn style(&self, index: usize) -> (SignalTone, bool);
}
/// Immutable membership of one dense projection. Keeping the allocation
/// alive prevents an unrelated projection reusing its address.
pub struct SignalIndex<K>(Arc<HashMap<K, usize>>);
impl<K: Eq + Hash> SignalIndex<K> {
    pub fn slot(&self, key: &K) -> Option<usize> {
        self.0.get(key).copied()
    }
    pub fn source<'a>(&self, map: &'a SignalMap<K>) -> Option<&'a dyn SignalSource> {
        if map.local.is_empty() && Arc::ptr_eq(&self.0, &map.index) {
            map.values.as_deref()
        } else {
            None
        }
    }
}

#[derive(Clone, Default)]
pub struct SignalMap<K> {
    index: Arc<HashMap<K, usize>>,
    values: Option<Arc<dyn SignalSource>>,
    local: HashMap<K, Arc<SignalView>>,
}
impl<K: Eq + Hash + Copy> SignalMap<K> {
    pub fn shared(index: Arc<HashMap<K, usize>>, values: Arc<dyn SignalSource>) -> Self {
        Self {
            index,
            values: Some(values),
            local: HashMap::new(),
        }
    }
    /// Dense indices are valid only for snapshots sharing this exact index.
    /// A locally edited map needs the ordinary keyed lookup.
    pub fn projection(&self) -> Option<SignalIndex<K>> {
        (self.local.is_empty() && self.values.is_some()).then(|| SignalIndex(self.index.clone()))
    }
    pub fn get(&self, key: &K) -> Option<&Arc<SignalView>> {
        if let Some(i) = self.index.get(key) {
            return Some(self.values.as_ref()?.signal(*i));
        }
        self.local.get(key)
    }
    /// Color and bus width are enough to draw ordinary wires and contacts.
    pub fn style(&self, key: &K) -> Option<(SignalTone, bool)> {
        if let Some(i) = self.index.get(key) {
            return Some(self.values.as_ref()?.style(*i));
        }
        self.local.get(key).map(|v| (v.tone, v.binary.len() > 1))
    }
    pub fn contains_key(&self, key: &K) -> bool {
        self.index.contains_key(key) || self.local.contains_key(key)
    }
    pub fn len(&self) -> usize {
        self.index.len() + self.local.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn insert(&mut self, key: K, value: Arc<SignalView>) {
        if !self.index.is_empty() {
            Arc::make_mut(&mut self.index).remove(&key);
        }
        self.local.insert(key, value);
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        Arc::make_mut(&mut self.index).retain(|key, _| keep(key));
        self.local.retain(|key, _| keep(key));
    }
}
impl<K: Eq + Hash + Copy> std::ops::Index<&K> for SignalMap<K> {
    type Output = Arc<SignalView>;
    fn index(&self, key: &K) -> &Self::Output {
        self.get(key).expect("missing signal")
    }
}
