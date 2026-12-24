use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// A point in time in milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// Creates a timestamp from milliseconds since the Unix epoch.
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Returns the milliseconds since the Unix epoch.
    pub const fn as_millis(self) -> i64 {
        self.0
    }

    /// Returns the time from `earlier` to `self`. The result is negative if
    /// `earlier` is the later time.
    pub const fn since(self, earlier: Self) -> TimeSpan {
        TimeSpan(self.0.saturating_sub(earlier.0))
    }
}

/// A signed duration in milliseconds.
///
/// Values outside the range of `i64` saturate at the numeric bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TimeSpan(i64);

impl TimeSpan {
    /// A duration of zero.
    pub const ZERO: Self = Self(0);

    /// Creates a duration from milliseconds.
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Creates a duration from seconds.
    pub const fn from_secs(secs: i64) -> Self {
        Self(secs.saturating_mul(1_000))
    }

    /// Creates a duration from minutes.
    pub const fn from_mins(mins: i64) -> Self {
        Self(mins.saturating_mul(60_000))
    }

    /// Creates a duration from hours.
    pub const fn from_hours(hours: i64) -> Self {
        Self(hours.saturating_mul(3_600_000))
    }

    /// Creates a duration from days of 24 hours.
    pub const fn from_days(days: i64) -> Self {
        Self(days.saturating_mul(86_400_000))
    }

    /// Returns the duration in milliseconds.
    pub const fn as_millis(self) -> i64 {
        self.0
    }
}

/// A finite number.
#[derive(Debug, Clone, Copy)]
pub struct Number(f64);

impl Number {
    /// Creates a number. Returns `None` if the value is infinite or NaN.
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value + 0.0))
    }

    /// Returns the value as `f64`.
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

/// The value of a named field of an event, such as an account or a measurement.
///
/// The text `"1"` and the number `1` are not equal.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    /// A text. The comparison is case-sensitive.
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

/// A classified event.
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
    /// Creates an event of the given kind that occurred at `entity`.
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

    /// Sets the value with this name.
    pub fn with_value(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.values.insert(name.into(), value.into());
        self
    }

    /// Sets the identifier of the original record. Events with the same source
    /// are counted once.
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// Returns the id. The id is unique within a run.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Returns the entity where the event occurred.
    pub fn entity(&self) -> &str {
        &self.entity
    }

    /// Returns the time of occurrence.
    pub fn at(&self) -> Timestamp {
        self.at
    }

    /// Returns the tags.
    pub fn tags(&self) -> &BTreeSet<String> {
        &self.tags
    }

    /// Returns the value with this name.
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    /// Returns all values by name.
    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.values
    }

    /// Returns the identifier of the original record.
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
