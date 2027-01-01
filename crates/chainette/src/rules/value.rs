use std::fmt;

use crate::{Event, Pattern, Relation};

/// The number that the event of a pattern has for a value, for the comparison with the number of
/// another event.
///
/// ```
/// use chainette::{
///     Correlator, Event, EventValue, Number, Outcome, Pattern, Relation, Rule, RuleSet,
///     TimeLimit, TimeSpan, Timestamp, Topology,
/// };
///
/// let refund = Rule::new("refund-exceeds-payment", Outcome::emit("wrong_refund", "refund"))
///     .event(Pattern::one("paid").kind("paid"))
///     .event(Pattern::one("refund").kind("refund"))
///     .relate(EventValue::new("amount", "refund").gt(EventValue::new("amount", "paid")))
///     .time(TimeLimit::new("paid", "refund", TimeSpan::from_days(30)));
/// let rules = RuleSet::builder().rule(refund).build()?;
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
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EventValue {
    /// The name of the value.
    pub value: String,
    /// The pattern name.
    pub of: String,
}

impl EventValue {
    /// Creates a reference to the number that the event of the pattern `of` has for `value`.
    pub fn new(value: impl Into<String>, of: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            of: of.into(),
        }
    }

    /// Requires a number greater than `other`.
    pub fn gt(self, other: Self) -> Relation {
        self.compared(Operator::Gt, other)
    }

    /// Requires a number greater than or equal to `other`.
    pub fn gte(self, other: Self) -> Relation {
        self.compared(Operator::Gte, other)
    }

    /// Requires a number less than `other`.
    pub fn lt(self, other: Self) -> Relation {
        self.compared(Operator::Lt, other)
    }

    /// Requires a number less than or equal to `other`.
    pub fn lte(self, other: Self) -> Relation {
        self.compared(Operator::Lte, other)
    }

    pub(crate) fn compared(self, operator: Operator, other: Self) -> Relation {
        Relation::Value {
            first: self,
            operator,
            second: other,
        }
    }

    /// Returns `false` if the reference is to this pattern and the event has no number for the
    /// value.
    pub(crate) fn accepts(&self, pattern: &Pattern, event: &Event) -> bool {
        self.of != pattern.name || self.number(event).is_some()
    }

    pub(crate) fn number(&self, event: &Event) -> Option<f64> {
        event.value(&self.value)?.as_number()
    }
}

/// The sum of the numbers that the events of a pattern have for a value, for the comparison with
/// the number of another event.
///
/// The sum contains all events that satisfy the other conditions of the rule. The pattern requires
/// a count. The comparison is decided when the time limit of the pattern has passed, because later
/// events can change the sum.
///
/// ```
/// use chainette::{
///     Correlator, Count, Event, EventSum, EventValue, Number, Outcome, Pattern, Rule, RuleSet,
///     TimeLimit, TimeSpan, Timestamp, Topology,
/// };
///
/// let underpaid = Rule::new("underpaid", Outcome::emit("underpaid", "invoice"))
///     .event(Pattern::one("invoice").kind("invoice"))
///     .event(Pattern::many("payment", Count::at_least(1)).kind("payment"))
///     .relate(EventSum::new("amount", "payment").lt(EventValue::new("amount", "invoice")))
///     .time(TimeLimit::new("invoice", "payment", TimeSpan::from_secs(30)));
/// let rules = RuleSet::builder().rule(underpaid).build()?;
///
/// let event = |id: &str, kind: &str, second: i64, amount: f64| {
///     Event::new(id, kind, "shop", Timestamp::from_millis(second * 1_000))
///         .with_value("amount", Number::new(amount).unwrap())
/// };
/// let events = [
///     event("i", "invoice", 0, 100.0),
///     event("p1", "payment", 5, 60.0),
///     event("p2", "payment", 9, 30.0),
/// ];
/// let correlator = Correlator::new(rules, Topology::default())?;
/// let report = correlator.run(events, Timestamp::from_millis(60_000))?;
/// assert_eq!(report.created()[0].events()["payment"], ["p1", "p2"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EventSum {
    /// The name of the value.
    pub value: String,
    /// The pattern name.
    pub of: String,
}

impl EventSum {
    /// Creates a reference to the sum of `value` for the events of the pattern `of`.
    pub fn new(value: impl Into<String>, of: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            of: of.into(),
        }
    }

    /// Requires a sum greater than `other`.
    pub fn gt(self, other: EventValue) -> Relation {
        self.compared(Operator::Gt, other)
    }

    /// Requires a sum greater than or equal to `other`.
    pub fn gte(self, other: EventValue) -> Relation {
        self.compared(Operator::Gte, other)
    }

    /// Requires a sum less than `other`.
    pub fn lt(self, other: EventValue) -> Relation {
        self.compared(Operator::Lt, other)
    }

    /// Requires a sum less than or equal to `other`.
    pub fn lte(self, other: EventValue) -> Relation {
        self.compared(Operator::Lte, other)
    }

    pub(crate) fn compared(self, operator: Operator, other: EventValue) -> Relation {
        Relation::Sum {
            first: self,
            operator,
            second: other,
        }
    }
}

/// The operator of [`Relation::Value`] and [`Relation::Sum`]. The text form is the key in a rule
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operator {
    /// The first number is greater than the second number.
    Gt,
    /// The first number is greater than or equal to the second number.
    Gte,
    /// The first number is less than the second number.
    Lt,
    /// The first number is less than or equal to the second number.
    Lte,
}

impl Operator {
    pub(crate) fn accepts(self, first: f64, second: f64) -> bool {
        match self {
            Self::Gt => first > second,
            Self::Gte => first >= second,
            Self::Lt => first < second,
            Self::Lte => first <= second,
        }
    }

    pub(crate) fn sign(self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Gte => ">=",
            Self::Lt => "<",
            Self::Lte => "<=",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
        }
    }
}

impl fmt::Display for Operator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.key())
    }
}
