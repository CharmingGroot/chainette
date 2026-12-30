use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use crate::Event;

type Function = Arc<dyn Fn(&[&Event]) -> bool + Send + Sync>;

/// Conditions implemented in Rust, with the names that rules use for them.
///
/// A rule refers to a function with [`Relation::Function`](crate::Relation::Function).
/// The function receives one event for each pattern of the relation, in the order of
/// the relation, and returns `true` if the condition is satisfied.
///
/// A function must return the same result for the same events. The number and the
/// order of the calls are not specified.
///
/// ```
/// use chainette::{
///     Correlator, Event, Functions, Number, Outcome, Pattern, Relation, Rule, RuleSet,
///     TimeLimit, TimeSpan, Timestamp, Topology,
/// };
///
/// let functions = Functions::new().with("exceeds_tolerance", |events| {
///     let amount = |event: &Event| event.value("amount").and_then(|value| value.as_number());
///     match (amount(events[0]), amount(events[1])) {
///         (Some(first), Some(second)) => first > second * 1.1,
///         _ => false,
///     }
/// });
/// let refund = Rule::new("refund-exceeds-tolerance", Outcome::emit("wrong_refund", "refund"))
///     .event(Pattern::one("paid").kind("paid"))
///     .event(Pattern::one("refund").kind("refund"))
///     .relate(Relation::function("exceeds_tolerance", ["refund", "paid"]))
///     .time(TimeLimit::new("paid", "refund", TimeSpan::from_days(30)));
/// let rules = RuleSet::builder().functions(functions).rule(refund).build()?;
///
/// let event = |id: &str, kind: &str, second: i64, amount: f64| {
///     Event::new(id, kind, "shop", Timestamp::from_millis(second * 1_000))
///         .with_value("amount", Number::new(amount).unwrap())
/// };
/// let events = [event("p", "paid", 0, 50.0), event("r", "refund", 9, 80.0)];
/// let correlator = Correlator::new(rules, Topology::default())?;
/// let report = correlator.run(events, Timestamp::from_millis(60_000))?;
/// assert_eq!(report.created().len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct Functions(BTreeMap<String, Function>);

impl Functions {
    /// Creates an empty collection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a function. A function with the same name is replaced.
    ///
    /// A panic in the function is not caught. It ends
    /// [`Correlator::run`](crate::Correlator::run) without a result and continues in the
    /// caller. The function should return `false` for events with missing or unexpected
    /// values.
    pub fn with(
        mut self,
        name: impl Into<String>,
        function: impl Fn(&[&Event]) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.0.insert(name.into(), Arc::new(function));
        self
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// Returns `false` if the function does not exist.
    pub(crate) fn accepts(&self, name: &str, events: &[&Event]) -> bool {
        self.0.get(name).is_some_and(|function| function(events))
    }
}

impl fmt::Debug for Functions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}
