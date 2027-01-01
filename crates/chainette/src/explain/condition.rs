use std::collections::BTreeMap;
use std::fmt;

use crate::rules::Range;
use crate::{Field, Limit, Number, TimeSpan, Timestamp, Value};

/// Named values of a [`Condition`].
pub(crate) type Values = BTreeMap<String, ConditionValue>;

/// The conditions of a rule, evaluated for given events.
///
/// The conditions are evaluated in order. Each condition is evaluated together
/// with the previous conditions, and the evaluation ends at the first failed
/// condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) result: Option<String>,
    pub(crate) until: Option<Timestamp>,
    pub(crate) events: BTreeMap<String, Vec<String>>,
    pub(crate) count: BTreeMap<String, usize>,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) selects_events: bool,
}

impl Explanation {
    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the id of the explained result, or `None` if the explanation was not requested
    /// with [`Explainer::explain_result`](crate::Explainer::explain_result).
    pub fn result(&self) -> Option<&str> {
        self.result.as_deref()
    }

    /// Returns the time of the decision for a provisional result. The conditions are
    /// evaluated as if no further events occur until then.
    pub fn until(&self) -> Option<Timestamp> {
        self.until
    }

    /// Returns `true` if one match of the rule contains all given events. A given
    /// event that only an absent entry selects is not part of a match. The result
    /// is `true` if this event does not prevent the match.
    pub fn is_match(&self) -> bool {
        self.failed().is_none()
    }

    /// Returns the ids of the events of one match for each pattern name. The
    /// result is empty if the rule does not match.
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) limits the length of
    /// each list.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns the number of all events of the match for each pattern with
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events).
    pub fn count(&self) -> &BTreeMap<String, usize> {
        &self.count
    }

    /// Returns all conditions in the order of evaluation.
    pub fn conditions(&self) -> &[Condition] {
        &self.conditions
    }

    /// Returns the first failed condition, or `None` if the rule matches.
    pub fn failed(&self) -> Option<&Condition> {
        let mut conditions = self.conditions.iter();
        conditions.find(|condition| condition.state == ConditionState::Failed)
    }

    /// Returns `true` if the entries of the rule select all given events.
    pub fn selects_events(&self) -> bool {
        self.selects_events
    }
}

/// A condition of a rule with its result.
///
/// The texts are intended for display and can change between versions. The same
/// information is available as values. The [reference] lists the names of the values for
/// each [`ConditionType`].
///
/// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#conditions
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub(crate) condition_type: ConditionType,
    pub(crate) patterns: Vec<String>,
    pub(crate) requirement: String,
    pub(crate) expected: Values,
    pub(crate) state: ConditionState,
    pub(crate) found: Found,
}

impl Condition {
    /// Returns the type of the condition.
    pub fn condition_type(&self) -> ConditionType {
        self.condition_type
    }

    /// Returns the names of the patterns that the condition refers to.
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Returns a description of the condition.
    pub fn requirement(&self) -> &str {
        &self.requirement
    }

    /// Returns the result.
    pub fn state(&self) -> ConditionState {
        self.state
    }

    /// Returns the events or values that determined the result.
    pub fn found(&self) -> Option<&str> {
        self.found.text.as_deref()
    }

    /// Returns the values that the rule requires, such as `gte` for a count. Durations are
    /// numbers of milliseconds, with names that end in `_ms`.
    pub fn expected_values(&self) -> &BTreeMap<String, ConditionValue> {
        &self.expected
    }

    /// Returns the values that determined the result, such as `count` for a count. A value
    /// that does not exist is omitted.
    pub fn found_values(&self) -> &BTreeMap<String, ConditionValue> {
        &self.found.values
    }
}

/// The type of a [`Condition`]. The text form is the key of the condition in a rule file, if
/// the condition has a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ConditionType {
    /// The entries select all given events. The condition is listed only if it failed.
    Given,
    /// An entry selects events.
    Events,
    /// The cause is an entity without an event.
    Silent,
    /// Different entries match events with different sources. The condition is listed only
    /// if it failed.
    Source,
    /// A time limit.
    Time,
    /// The relation [`Relation::Same`](crate::Relation::Same).
    Same,
    /// The relation [`Relation::Different`](crate::Relation::Different).
    Different,
    /// The relation [`Relation::Shared`](crate::Relation::Shared).
    Shared,
    /// The relation [`Relation::Linked`](crate::Relation::Linked).
    Linked,
    /// The relation [`Relation::CutOff`](crate::Relation::CutOff).
    CutOff,
    /// The relation [`Relation::Value`](crate::Relation::Value).
    Value,
    /// The relation [`Relation::Function`](crate::Relation::Function).
    Function,
    /// The minimum number of events or of distinct values.
    Count,
    /// The minimum of a sum, or the relation [`Relation::Sum`](crate::Relation::Sum).
    Sum,
    /// The minimum percentage of the related entities, set with
    /// [`Rule::relate_min_percent`](crate::Rule::relate_min_percent).
    MinPercent,
    /// No event matches an entry with `count: 0`.
    Absent,
    /// The event occurred in the period of the rule.
    Valid,
    /// No other match of the rule contains the event of a pattern with
    /// [`Pattern::once`](crate::Pattern::once).
    Once,
    /// No previous rule of `first_match` has a result.
    FirstMatch,
    /// No event at the entity explains the given events. The condition applies to a cause
    /// without an event.
    Unexplained,
    /// No exception applies.
    Exceptions,
}

impl fmt::Display for ConditionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Given => "given",
            Self::Events => "events",
            Self::Silent => "silent",
            Self::Source => "source",
            Self::Time => "time",
            Self::Same => "same",
            Self::Different => "different",
            Self::Shared => "shared",
            Self::Linked => "linked",
            Self::CutOff => "cut_off",
            Self::Value => "value",
            Self::Function => "function",
            Self::Count => "count",
            Self::Sum => "sum",
            Self::MinPercent => "min_percent",
            Self::Absent => "absent",
            Self::Valid => "valid",
            Self::Once => "once",
            Self::FirstMatch => "first_match",
            Self::Unexplained => "unexplained",
            Self::Exceptions => "exceptions",
        })
    }
}

/// A value of a [`Condition`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConditionValue {
    /// A count or a duration in milliseconds.
    Integer(i64),
    /// A limit, a sum or a number of an event.
    Number(Number),
    /// A name, an id, a time or a text of an event.
    Text(String),
    /// A list, such as the ids of events.
    List(Vec<ConditionValue>),
    /// Values by name or by id.
    Map(BTreeMap<String, ConditionValue>),
}

impl From<u32> for ConditionValue {
    fn from(count: u32) -> Self {
        Self::Integer(count.into())
    }
}

impl From<usize> for ConditionValue {
    fn from(count: usize) -> Self {
        Self::Integer(i64::try_from(count).unwrap_or(i64::MAX))
    }
}

impl From<TimeSpan> for ConditionValue {
    fn from(span: TimeSpan) -> Self {
        Self::Integer(span.as_millis())
    }
}

impl From<Timestamp> for ConditionValue {
    fn from(time: Timestamp) -> Self {
        Self::Text(time.to_string())
    }
}

impl From<&str> for ConditionValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<&String> for ConditionValue {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl From<&Value> for ConditionValue {
    fn from(value: &Value) -> Self {
        match value {
            Value::Text(text) => Self::Text(text.clone()),
            Value::Number(number) => Self::Number(*number),
        }
    }
}

impl From<&Field> for ConditionValue {
    fn from(field: &Field) -> Self {
        match field {
            Field::Entity => "entity".into(),
            Field::Kind => "kind".into(),
            Field::Tag => "tag".into(),
            Field::Group(kind) => map([("group", Some(kind.into()))]),
            Field::Value(name) => map([("value", Some(name.into()))]),
        }
    }
}

impl From<&Limit> for ConditionValue {
    fn from(limit: &Limit) -> Self {
        let mut values = bounds(limit.range);
        if let Some(peers) = &limit.peers {
            let peers = [
                ("group", Some((&peers.group).into())),
                ("ratio", Some(Self::Map(bounds(peers.ratio)))),
                ("count", Some(map([("gte", Some(peers.at_least.into()))]))),
                ("within_ms", Some(peers.within.into())),
            ];
            values.insert("peers".to_owned(), map(peers));
        }
        Self::Map(values)
    }
}

impl<T: Into<ConditionValue>> FromIterator<T> for ConditionValue {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        Self::List(values.into_iter().map(Into::into).collect())
    }
}

/// Returns the values that are not `None`.
pub(crate) fn values<const N: usize>(values: [(&str, Option<ConditionValue>); N]) -> Values {
    let values = values.into_iter();
    values
        .filter_map(|(name, value)| Some((name.to_owned(), value?)))
        .collect()
}

pub(crate) fn map<const N: usize>(of: [(&str, Option<ConditionValue>); N]) -> ConditionValue {
    ConditionValue::Map(values(of))
}

pub(crate) fn number(number: f64) -> Option<ConditionValue> {
    Number::new(number).map(ConditionValue::Number)
}

fn bounds(range: Range) -> Values {
    let bound = |bound: Option<(f64, bool)>, names: [&str; 2]| {
        let (limit, includes_bound) = bound?;
        Some((
            names[usize::from(includes_bound)].to_owned(),
            number(limit)?,
        ))
    };
    let bounds = [
        bound(range.above, ["gt", "gte"]),
        bound(range.below, ["lt", "lte"]),
    ];
    bounds.into_iter().flatten().collect()
}

/// The events or values that determined the result of a condition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) text: Option<String>,
    pub(crate) values: Values,
}

impl Found {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self {
            text: Some(text.into()),
            values: Values::new(),
        }
    }

    pub(crate) fn with(mut self, name: &str, value: impl Into<ConditionValue>) -> Self {
        self.values.insert(name.to_owned(), value.into());
        self
    }
}

/// The result of a [`Condition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConditionState {
    /// The condition and all previous conditions are satisfied.
    Satisfied,
    /// The condition is not satisfied together with the previous conditions.
    Failed,
    /// A previous condition failed.
    NotEvaluated,
}

impl fmt::Display for ConditionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Satisfied => "satisfied",
            Self::Failed => "failed",
            Self::NotEvaluated => "not evaluated",
        })
    }
}
