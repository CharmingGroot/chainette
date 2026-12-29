use std::collections::{BTreeMap, BTreeSet};

use super::{Rule, RuleError, RuleProblem};
use crate::{Event, Timestamp, Value};

/// Excludes results of rules, such as the results for a test machine or for a period of
/// maintenance.
///
/// The conditions refer to the event that provides the entity of the created event, or to
/// the cause. If the pattern of this event has a count, each of its events must satisfy the
/// conditions. An exception requires at least one entity, value or limit of the period, and
/// applies if all given conditions are satisfied.
///
/// ```
/// use chainette::{
///     Correlator, Event, Exception, Outcome, Pattern, Rule, RuleSet, Timestamp, Topology,
/// };
///
/// let disk_full = Rule::new("disk-full", Outcome::emit("disk_full", "d"))
///     .event(Pattern::one("d").kind("no_space"));
/// let test_machine = Exception::new("test machine").rule("disk-full").entity("test-1");
/// let rules = RuleSet::builder().rule(disk_full).exception(test_machine).build()?;
///
/// let at = Timestamp::from_millis(0);
/// let events = [
///     Event::new("e1", "no_space", "test-1", at),
///     Event::new("e2", "no_space", "db-1", at),
/// ];
/// let report = Correlator::new(rules, Topology::default())?.run(events, at)?;
///
/// assert_eq!(report.created().len(), 1);
/// assert_eq!(report.created()[0].event().entity(), "db-1");
/// assert_eq!(report.excluded()[0].entity(), "test-1");
/// assert_eq!(report.excluded()[0].reason(), "test machine");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Exception {
    reason: String,
    rules: BTreeSet<String>,
    entities: BTreeSet<String>,
    values: BTreeMap<String, BTreeSet<Value>>,
    from: Option<Timestamp>,
    until: Option<Timestamp>,
}

impl Exception {
    /// Creates an exception for all rules. The report contains the reason for each excluded
    /// result.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            rules: BTreeSet::new(),
            entities: BTreeSet::new(),
            values: BTreeMap::new(),
            from: None,
            until: None,
        }
    }

    /// Limits the exception to the rule with this id. Several calls add several rules.
    pub fn rule(mut self, id: impl Into<String>) -> Self {
        self.rules.insert(id.into());
        self
    }

    /// Requires that the event occurred at this entity. With several calls, one of the
    /// entities is sufficient.
    pub fn entity(mut self, entity: impl Into<String>) -> Self {
        self.entities.insert(entity.into());
        self
    }

    /// Requires that the event has this value. With several calls for the same name, one of
    /// the values is sufficient. A cause without an event has no values.
    pub fn value(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        let values = self.values.entry(name.into()).or_default();
        values.insert(value.into());
        self
    }

    /// Requires that the event occurred at or after this time. For a cause without an
    /// event, the time of the first explained event is used.
    pub fn valid_from(mut self, from: Timestamp) -> Self {
        self.from = Some(from);
        self
    }

    /// Requires that the event occurred before this time. For a cause without an event, the
    /// time of the first explained event is used.
    pub fn valid_until(mut self, until: Timestamp) -> Self {
        self.until = Some(until);
        self
    }

    /// Returns the reason.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Returns `true` if the exception is not limited to other rules.
    pub(super) fn can_apply_to(&self, rule: &Rule) -> bool {
        self.rules.is_empty() || self.rules.contains(&rule.id)
    }

    /// Returns `true` if the event or the cause satisfies all conditions.
    pub(super) fn includes(&self, base: &Base<'_>) -> bool {
        let has_value = |name: &str, accepted: &BTreeSet<Value>| {
            let value = base.event.and_then(|event| event.value(name));
            value.is_some_and(|value| accepted.contains(value))
        };
        (self.entities.is_empty() || self.entities.contains(base.entity))
            && self.values.iter().all(|(name, of)| has_value(name, of))
            && self.from.is_none_or(|from| from <= base.at)
            && self.until.is_none_or(|until| base.at < until)
    }

    /// `is_known` returns `true` for the id of a rule.
    pub(crate) fn errors(&self, is_known: impl Fn(&str) -> bool) -> Vec<RuleError> {
        let mut found = Vec::new();
        if self.reason.trim().is_empty() {
            found.push(RuleProblem::NoReason);
        }
        let has_period = self.from.is_some() || self.until.is_some();
        if self.entities.is_empty() && self.values.is_empty() && !has_period {
            found.push(RuleProblem::NoCondition(self.reason.clone()));
        }
        if self
            .from
            .zip(self.until)
            .is_some_and(|(from, until)| from >= until)
        {
            found.push(RuleProblem::EmptyPeriod(self.reason.clone()));
        }
        let unknown = self.rules.iter().filter(|id| !is_known(id)).cloned();
        found.extend(unknown.map(RuleProblem::UnknownRule));
        found.into_iter().map(RuleError::of_all).collect()
    }
}

/// The event or the cause without an event to which the conditions of an [`Exception`]
/// refer.
#[derive(Clone, Copy)]
pub(crate) struct Base<'a> {
    pub(crate) entity: &'a str,
    pub(crate) at: Timestamp,
    pub(crate) event: Option<&'a Event>,
}

impl<'a> From<&'a Event> for Base<'a> {
    fn from(event: &'a Event) -> Self {
        Self {
            entity: event.entity(),
            at: event.at(),
            event: Some(event),
        }
    }
}
