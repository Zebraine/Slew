//! Cause-neutral subject and budget context shared by document validators.
use crate::Id;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidationContext {
    pub circuit: Option<Id>,
    pub item: Option<Id>,
    pub field: &'static str,
    pub budget: Option<(usize, usize)>,
    /// Scoped instance path when a hierarchy depth check fails.
    pub path: Vec<Id>,
}

impl ValidationContext {
    pub fn at(&mut self, circuit: Option<Id>, item: Option<Id>, field: &'static str) {
        *self = Self {
            circuit,
            item,
            field,
            budget: None,
            path: Vec::new(),
        };
    }

    pub fn limit(&mut self, field: &'static str, actual: usize, limit: usize) {
        self.field = field;
        self.budget = Some((actual, limit));
    }
}
