use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use crate::matching::{self, Ignored, Match};
use crate::{
    Errors, Event, Finding, IgnoredValue, Outcome, Report, Rule, RuleError, RuleSet, Timestamp,
    Topology, Value,
};

/// Applies a [`RuleSet`] to events, using a [`Topology`].
///
/// ```
/// use chainette::{
///     Correlator, Count, Event, Field, Outcome, Pattern, Relation, Rule, RuleSet, TimeSpan,
///     Timestamp, Topology,
/// };
///
/// let paid_twice = Rule::new("paid-twice", Outcome::emit("double_charge", "p"))
///     .event(
///         Pattern::many("p", Count::at_least(2).within(TimeSpan::from_mins(10))).kind("paid"),
///     )
///     .relate(Relation::same(Field::value("order"), ["p"]));
/// let rules = RuleSet::builder().rule(paid_twice).build()?;
/// let correlator = Correlator::new(rules, Topology::default())?;
///
/// let paid = |id: &str, order: &str, second: i64| {
///     Event::new(id, "paid", "shop", Timestamp::from_millis(second * 1_000))
///         .with_value("order", order)
/// };
/// let events = [paid("p1", "A7", 0), paid("p2", "B1", 20), paid("p3", "A7", 30)];
/// let report = correlator.run(events, Timestamp::from_millis(60_000))?;
///
/// let finding = report.findings().next().unwrap();
/// assert_eq!(finding.event().kind(), "double_charge");
/// assert_eq!(finding.events()["p"], ["p1", "p3"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct Correlator {
    rules: RuleSet,
    topology: Topology,
}

impl Correlator {
    /// Creates a correlator. Returns an error if the rules refer to link kinds
    /// or group kinds that the topology does not contain.
    pub fn new(rules: RuleSet, topology: Topology) -> Result<Self, Errors<RuleError>> {
        rules.check_topology(&topology)?;
        Ok(Self { rules, topology })
    }

    /// Applies the rules to the events. The order of the events has no effect
    /// on the result.
    ///
    /// `as_of` is the time up to which the events are complete. The absence of
    /// an event is confirmed only if its time limit ends at or before `as_of`.
    ///
    /// Identical copies of an event are counted once. Rules with
    /// [`Outcome::Cause`] are not applied yet.
    pub fn run(
        &self,
        events: impl IntoIterator<Item = Event>,
        as_of: Timestamp,
    ) -> Result<Report, Errors<EventError>> {
        let mut events = checked(events)?;
        let (ignored, reported) = self.ignored(&events);
        let mut ids: BTreeSet<String> = events.iter().map(|event| event.id().to_owned()).collect();
        let given = events.len();
        let mut created: Vec<Finding> = Vec::new();
        for rule in self.rules.rules() {
            let Outcome::Emit { kind, entity, keep } = &rule.outcome else {
                continue;
            };
            let found = matching::matches(rule, &events, &ignored, &self.topology, as_of);
            let mut seen = BTreeSet::new();
            let mut numbers = 1..;
            for Match { at, events: of } in found {
                let place = rule
                    .patterns
                    .iter()
                    .position(|pattern| pattern.name == *entity)
                    .and_then(|pattern| of[pattern].last());
                let Some(&place) = place else { continue };
                let mut all: Vec<usize> = of.iter().flatten().copied().collect();
                all.sort_unstable_by_key(|&event| (events[event].at(), event));
                if !seen.insert((events[place].entity().to_owned(), all.clone())) {
                    continue;
                }
                for used in all.iter().filter_map(|event| event.checked_sub(given)) {
                    created[used].is_used = true;
                }
                let id = numbers
                    .by_ref()
                    .map(|number: u64| format!("{}#{number}", rule.id))
                    .find(|id| !ids.contains(id))
                    .unwrap_or_default();
                ids.insert(id.clone());
                let mut event = Event::new(id, kind, events[place].entity(), at);
                for name in keep {
                    let mut sources = [&place].into_iter().chain(all.iter().rev());
                    let value = sources.find_map(|&event| events[event].value(name));
                    if let Some(value) = value {
                        event = event.with_value(name, value.clone());
                    }
                }
                created.push(finding(rule, event.clone(), &of, &events));
                events.push(event);
            }
        }
        Ok(Report {
            created,
            ignored: reported,
        })
    }

    fn ignored(&self, events: &[Event]) -> (Ignored, Vec<IgnoredValue>) {
        let mut ignored = self.rules.ignored.clone();
        let mut reported = Vec::new();
        for (field, &limit) in &self.rules.ignored_above {
            let mut counts: BTreeMap<Value, usize> = BTreeMap::new();
            for event in events {
                for value in matching::values(event, field, &self.topology) {
                    *counts.entry(value).or_default() += 1;
                }
            }
            let listed = ignored.entry(field.clone()).or_default();
            for (value, events) in counts {
                if u32::try_from(events).is_ok_and(|events| events <= limit) {
                    continue;
                }
                if listed.insert(value.clone()) {
                    reported.push(IgnoredValue {
                        field: field.clone(),
                        value,
                        events,
                    });
                }
            }
        }
        (ignored, reported)
    }
}

fn finding(rule: &Rule, event: Event, of: &[Vec<usize>], events: &[Event]) -> Finding {
    let ids = |of: &Vec<usize>| of.iter().map(|&i| events[i].id().to_owned()).collect();
    Finding {
        event,
        rule: rule.id.clone(),
        version: rule.version,
        events: rule
            .patterns
            .iter()
            .zip(of)
            .map(|(pattern, of)| (pattern.name.clone(), ids(of)))
            .collect(),
        is_used: false,
    }
}

/// Sorts the events by id, which makes the result independent of the input order.
fn checked(events: impl IntoIterator<Item = Event>) -> Result<Vec<Event>, Errors<EventError>> {
    let mut by_id: BTreeMap<String, Event> = BTreeMap::new();
    let mut errors = BTreeSet::new();
    for event in events {
        if [event.id(), event.kind(), event.entity()]
            .iter()
            .any(|name| name.trim().is_empty())
        {
            errors.insert(EventError::EmptyName(event.id().to_owned()));
        }
        match by_id.get(event.id()) {
            Some(known) if *known != event => {
                errors.insert(EventError::DuplicateId(event.id().to_owned()));
            }
            Some(_) => {}
            None => {
                by_id.insert(event.id().to_owned(), event);
            }
        }
    }
    Errors::check(errors.into_iter().collect())?;
    Ok(by_id.into_values().collect())
}

/// An error in the input events. Each variant contains the id of the event.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum EventError {
    /// The id, the kind or the entity is empty.
    EmptyName(String),
    /// Two different events have the same id.
    DuplicateId(String),
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName(id) => write!(f, "event `{id}` has an empty id, kind or entity"),
            Self::DuplicateId(id) => write!(f, "different events have the id `{id}`"),
        }
    }
}

impl Error for EventError {}
