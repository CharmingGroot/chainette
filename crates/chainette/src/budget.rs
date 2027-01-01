use std::cell::Cell;

/// The limit for the comparisons of a rule. The following steps count as one
/// comparison: the comparison of an event with the assigned events, if the event is
/// within the time limits and has a value or an entity that a relation requires, each further
/// combination of common values or of counted events, and each event that determines
/// a time of a cause without an event.
#[derive(Debug)]
pub(crate) struct Budget {
    limit: u64,
    used: Cell<u64>,
}

impl Budget {
    pub(crate) const fn new(limit: u64) -> Self {
        Self {
            limit,
            used: Cell::new(0),
        }
    }

    pub(crate) const fn unlimited() -> Self {
        Self::new(u64::MAX)
    }

    pub(crate) const fn limit(&self) -> u64 {
        self.limit
    }

    /// Returns `false` if the comparisons exceed the limit.
    pub(crate) fn take(&self, comparisons: u64) -> bool {
        self.used.set(self.used.get().saturating_add(comparisons));
        !self.is_exceeded()
    }

    pub(crate) fn is_exceeded(&self) -> bool {
        self.used.get() > self.limit
    }

    pub(crate) fn used(&self) -> u64 {
        self.used.get()
    }
}
