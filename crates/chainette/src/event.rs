use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// A point in time, in milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// A timestamp from milliseconds since the Unix epoch.
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Milliseconds since the Unix epoch.
    pub const fn as_millis(self) -> i64 {
        self.0
    }

    /// The span from `earlier` to `self`, negative when `earlier` is later.
    pub const fn since(self, earlier: Self) -> TimeSpan {
        TimeSpan(self.0.saturating_sub(earlier.0))
    }
}

/// A length of time in milliseconds. It can be negative.
///
/// A length outside the range of `i64` milliseconds is capped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TimeSpan(i64);

impl TimeSpan {
    /// No time.
    pub const ZERO: Self = Self(0);

    /// A span of milliseconds.
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// A span of seconds.
    pub const fn from_secs(secs: i64) -> Self {
        Self(secs.saturating_mul(1_000))
    }

    /// A span of minutes.
    pub const fn from_mins(mins: i64) -> Self {
        Self(mins.saturating_mul(60_000))
    }

    /// A span of hours.
    pub const fn from_hours(hours: i64) -> Self {
        Self(hours.saturating_mul(3_600_000))
    }

    /// A span of days of 24 hours.
    pub const fn from_days(days: i64) -> Self {
        Self(days.saturating_mul(86_400_000))
    }

    /// The span in milliseconds.
    pub const fn as_millis(self) -> i64 {
        self.0
    }
}

/// A finite number.
#[derive(Debug, Clone, Copy)]
pub struct Number(f64);

impl Number {
    /// `None` for an infinite value or NaN.
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value + 0.0))
    }

    /// The number as `f64`.
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Number {}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Number {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// A named value of an event, such as an account or a measurement.
///
/// The text `"1"` and the number `1` are different values.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    /// A text, compared as it is.
    Text(String),
    /// A number.
    Number(Number),
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<Number> for Value {
    fn from(number: Number) -> Self {
        Self::Number(number)
    }
}

/// An event whose type is already known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    id: String,
    kind: String,
    entity: String,
    at: Timestamp,
    tags: BTreeSet<String>,
    values: BTreeMap<String, Value>,
    source: Option<String>,
}

impl Event {
    /// An event of type `kind` that occurred at `entity`.
    pub fn new(
        id: impl Into<String>,
        kind: impl Into<String>,
        entity: impl Into<String>,
        at: Timestamp,
    ) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            entity: entity.into(),
            at,
            tags: BTreeSet::new(),
            values: BTreeMap::new(),
            source: None,
        }
    }

    /// Adds a tag.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.insert(tag.into());
        self
    }

    /// Sets a named value.
    pub fn with_value(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.values.insert(name.into(), value.into());
        self
    }

    /// Names the record the event came from. Events of one record that was
    /// given several types share a source and count once.
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// The id, unique among the events of one run.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The type.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The entity where the event occurred.
    pub fn entity(&self) -> &str {
        &self.entity
    }

    /// The time of occurrence.
    pub fn at(&self) -> Timestamp {
        self.at
    }

    /// The tags.
    pub fn tags(&self) -> &BTreeSet<String> {
        &self.tags
    }

    /// The value with this name.
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    /// All values by name.
    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    /// The record the event came from.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_rejects_what_cannot_be_ordered() {
        assert_eq!(Number::new(f64::NAN), None);
        assert_eq!(Number::new(f64::INFINITY), None);
        assert_eq!(Number::new(-0.0), Number::new(0.0));
        assert!(Number::new(2.0) > Number::new(-3.0));
    }

    #[test]
    fn spans_are_signed_and_capped() {
        let early = Timestamp::from_millis(1_000);
        let late = Timestamp::from_millis(61_000);
        assert_eq!(late.since(early), TimeSpan::from_mins(1));
        assert_eq!(early.since(late), TimeSpan::from_mins(-1));
        assert_eq!(TimeSpan::from_days(i64::MAX).as_millis(), i64::MAX);
        assert_eq!(
            Timestamp::from_millis(i64::MIN).since(Timestamp::from_millis(1)),
            TimeSpan::from_millis(i64::MIN)
        );
    }

    #[test]
    fn text_and_number_are_different_values() {
        let number = Number::new(1.0).map(Value::from);
        assert_ne!(Some(Value::from("1")), number);
    }
}
