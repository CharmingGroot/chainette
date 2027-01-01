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
/// order of the calls are not specified. With
/// [`Correlator::with_threads`](crate::Correlator::with_threads), several threads can call
/// a function at the same time.
///
/// ```
/// use chainette::{
///     Correlator, Event, Functions, Number, Outcome, Pattern, Relation, Rule, RuleSet,
///     TimeLimit, TimeSpan, Timestamp, Topology,
/// };
///
/// let functions = Functions::new().with("exceeds_order", |events| {
///     let number = |event: &Event, name| event.value(name).and_then(|value| value.as_number());
///     let [bill, order] = [events[0], events[1]];
///     match (number(bill, "amount"), number(order, "pieces"), number(order, "price")) {
///         (Some(amount), Some(pieces), Some(price)) => amount > pieces * price,
///         _ => false,
///     }
/// });
/// let billed = Rule::new("billed-more-than-ordered", Outcome::emit("billed_more", "bill"))
///     .event(Pattern::one("order").kind("ordered"))
///     .event(Pattern::one("bill").kind("billed"))
///     .relate(Relation::function("exceeds_order", ["bill", "order"]))
///     .time(TimeLimit::new("order", "bill", TimeSpan::from_days(30)));
/// let rules = RuleSet::builder().functions(functions).rule(billed).build()?;
///
/// let event = |id: &str, kind: &str, second: i64| {
///     Event::new(id, kind, "customer-1", Timestamp::from_millis(second * 1_000))
/// };
/// let number = |number: f64| Number::new(number).unwrap();
/// let events = [
///     event("o", "ordered", 0)
///         .with_value("pieces", number(4.0))
///         .with_value("price", number(25.0)),
///     event("b", "billed", 9).with_value("amount", number(130.0)),
/// ];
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
