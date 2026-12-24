use std::collections::BTreeMap;

use crate::{Event, Field, Value};

/// The result of a run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub(crate) created: Vec<Finding>,
    pub(crate) ignored: Vec<IgnoredValue>,
}

impl Report {
    /// Returns the created events that are not used by another rule, in the
    /// order of [`Report::created`].
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.created.iter().filter(|finding| !finding.is_used)
    }

    /// Returns all created events. The events are grouped by rule in the order
    /// of application, and sorted by time within each rule.
    pub fn created(&self) -> &[Finding] {
        &self.created
    }

    /// Returns the values excluded by
    /// [`RuleSetBuilder::ignore_above`](crate::RuleSetBuilder::ignore_above).
    pub fn ignored(&self) -> &[IgnoredValue] {
        &self.ignored
    }
}

/// An event created by a rule, with the matched events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub(crate) event: Event,
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) events: BTreeMap<String, Vec<String>>,
    pub(crate) is_used: bool,
}

impl Finding {
    /// Returns the created event.
    ///
    /// The id consists of the rule id and a number, such as `paid-twice#1`. The
    /// id is not stable between runs with different events.
    pub fn event(&self) -> &Event {
        &self.event
    }

    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the ids of the matched events for each pattern name, sorted by
    /// time. The list is empty for an absent event.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns `true` if another rule uses the created event.
    pub fn is_used(&self) -> bool {
        self.is_used
    }
}

/// A value excluded by
/// [`RuleSetBuilder::ignore_above`](crate::RuleSetBuilder::ignore_above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredValue {
    pub(crate) field: Field,
    pub(crate) value: Value,
    pub(crate) events: usize,
}

impl IgnoredValue {
    /// Returns the field.
    pub fn field(&self) -> &Field {
        &self.field
    }

    /// Returns the value.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Returns the number of input events with this value.
    pub fn events(&self) -> usize {
        self.events
    }
}
