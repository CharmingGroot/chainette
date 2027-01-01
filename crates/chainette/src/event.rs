use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[cfg(feature = "json")]
mod shared_names;
#[cfg(feature = "json")]
pub(crate) use shared_names::SharedNames;

const DAY: i64 = 86_400_000;

/// A point in time in milliseconds since the Unix epoch.
///
/// The text form is a date and time as defined by RFC 3339. A time without an
/// offset is rejected. Digits after the milliseconds are ignored.
///
/// ```
/// use chainette::Timestamp;
///
/// let time: Timestamp = "2026-01-05T19:00:00+09:00".parse()?;
/// assert_eq!(time.to_string(), "2026-01-05T10:00:00Z");
/// # Ok::<(), chainette::TimestampError>(())
/// ```
///
/// A [`TimeSpan`] can be added and subtracted. Results outside the range of `i64`
/// saturate at the numeric bounds.
///
/// ```
/// use std::time::SystemTime;
///
/// use chainette::{TimeSpan, Timestamp};
///
/// let now = Timestamp::from(SystemTime::now());
/// let earlier = now - TimeSpan::from_mins(5);
/// assert_eq!(now.since(earlier), TimeSpan::from_mins(5));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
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

impl Add<TimeSpan> for Timestamp {
    type Output = Self;

    fn add(self, span: TimeSpan) -> Self {
        Self(self.0.saturating_add(span.0))
    }
}

impl Sub<TimeSpan> for Timestamp {
    type Output = Self;

    fn sub(self, span: TimeSpan) -> Self {
        Self(self.0.saturating_sub(span.0))
    }
}

/// Digits after the milliseconds are ignored.
impl From<SystemTime> for Timestamp {
    fn from(time: SystemTime) -> Self {
        let millis = |span: Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
        match time.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(after) => Self(millis(after)),
            Err(error) => {
                let before = error.duration();
                let is_exact = before.subsec_nanos() % 1_000_000 == 0;
                Self((-millis(before)).saturating_sub(i64::from(!is_exact)))
            }
        }
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = date(self.0.div_euclid(DAY));
        let millis = self.0.rem_euclid(DAY);
        let (hour, minute) = (millis / 3_600_000, millis / 60_000 % 60);
        let (second, millis) = (millis / 1_000 % 60, millis % 1_000);
        write!(
            f,
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"
        )?;
        if millis > 0 {
            write!(f, ".{millis:03}")?;
        }
        f.write_str("Z")
    }
}

impl FromStr for Timestamp {
    type Err = TimestampError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse(text).map(Self).ok_or(TimestampError)
    }
}

/// The text is not a date and time with an offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampError;

impl fmt::Display for TimestampError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("expected a time with an offset, such as 2026-01-05T10:00:00Z")
    }
}

impl Error for TimestampError {}

/// Returns the date of a day since 1970-01-01. The computation uses periods of
/// 400 years, which start on March 1.
fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let (period, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day_of_month = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + period * 400 + i64::from(month <= 2);
    (year, month, day_of_month)
}

/// Returns the days since 1970-01-01.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let (period, year) = (year.div_euclid(400), year.rem_euclid(400));
    let month = (month + 9) % 12;
    let day = 365 * year + year / 4 - year / 100 + (153 * month + 2) / 5 + day - 1;
    period * 146_097 + day - 719_468
}

fn parse(text: &str) -> Option<i64> {
    let digits = |text: &str, length: usize| -> Option<i64> {
        let is_number = text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| text.parse().ok()).flatten()
    };
    let numbers = |text: &str, separator: char, lengths: [usize; 3]| -> Option<[i64; 3]> {
        let mut parts = text.split(separator);
        let mut next = |length| digits(parts.next()?, length);
        let numbers = [next(lengths[0])?, next(lengths[1])?, next(lengths[2])?];
        parts.next().is_none().then_some(numbers)
    };
    let (day, rest) = text.split_once(['T', 't', ' '])?;
    let [year, month, day] = numbers(day, '-', [4, 2, 2])?;
    let days = days(year, month, day);
    if date(days) != (year, month, day) {
        return None;
    }
    let (time, offset) = if let Some(time) = rest.strip_suffix(['Z', 'z']) {
        (time, 0)
    } else {
        let (time, offset) = rest.split_at_checked(rest.rfind(['+', '-'])?)?;
        let (hours, minutes) = offset[1..].split_once(':')?;
        let (hours, minutes) = (digits(hours, 2)?, digits(minutes, 2)?);
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let is_valid = hours < 24 && minutes < 60;
        (time, is_valid.then_some(sign * (hours * 60 + minutes))?)
    };
    let (time, millis) = match time.split_once('.') {
        Some((time, fraction)) => {
            if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (time, digits(&format!("{fraction:0<3}")[..3], 3)?)
        }
        None => (time, 0),
    };
    let [hour, minute, second] = numbers(time, ':', [2, 2, 2])?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = (hour * 60 + minute - offset) * 60 + second;
    Some(days * DAY + seconds * 1_000 + millis)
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

/// Formats the duration with the units of the rule files, such as `1h 30m`.
impl fmt::Display for TimeSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < 0 {
            f.write_str("-")?;
        }
        let mut rest = self.0.unsigned_abs();
        let mut separator = "";
        for (unit, millis) in [
            ("d", 86_400_000),
            ("h", 3_600_000),
            ("m", 60_000),
            ("s", 1_000),
            ("ms", 1),
        ] {
            if rest >= millis {
                write!(f, "{separator}{}{unit}", rest / millis)?;
                separator = " ";
                rest %= millis;
            }
        }
        if self.0 == 0 {
            f.write_str("0s")?;
        }
        Ok(())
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

impl Value {
    /// Returns the number, or `None` for a text.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(number.get()),
            Self::Text(_) => None,
        }
    }

    /// Returns the text, or `None` for a number.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Number(_) => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Number(number) => write!(f, "{}", number.0),
        }
    }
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
///
/// The clones of an event share its content, so that a clone requires little memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    at: Timestamp,
    content: Arc<Content>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Content {
    id: String,
    kind: Arc<str>,
    entity: String,
    tags: BTreeSet<String>,
    /// The values in the order of their names.
    values: Vec<(Arc<str>, Value)>,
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
        let content = Content {
            id: id.into(),
            kind: kind.into().into(),
            entity: entity.into(),
            tags: BTreeSet::new(),
            values: Vec::new(),
            source: None,
        };
        Self {
            at,
            content: Arc::new(content),
        }
    }

    /// Adds a tag.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.content).tags.insert(tag.into());
        self
    }

    /// Sets the value with this name.
    pub fn with_value(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        let (name, value) = (name.into(), value.into());
        let values = &mut Arc::make_mut(&mut self.content).values;
        match values.binary_search_by(|(known, _)| known.as_ref().cmp(name.as_str())) {
            Ok(position) => values[position].1 = value,
            Err(position) => {
                values.reserve_exact(1);
                values.insert(position, (name.into(), value));
            }
        }
        self
    }

    /// Sets the identifier of the original record. Events with the same source
    /// are counted once.
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.content).source = Some(source.into());
        self
    }

    /// Returns the id. The id is unique within a run.
    pub fn id(&self) -> &str {
        &self.content.id
    }

    /// Returns the kind.
    pub fn kind(&self) -> &str {
        &self.content.kind
    }

    /// Returns the entity where the event occurred.
    pub fn entity(&self) -> &str {
        &self.content.entity
    }

    /// Returns the time of occurrence.
    pub fn at(&self) -> Timestamp {
        self.at
    }

    /// Returns the tags.
    pub fn tags(&self) -> &BTreeSet<String> {
        &self.content.tags
    }

    /// Returns the value with this name.
    pub fn value(&self, name: &str) -> Option<&Value> {
        let values = &self.content.values;
        let position = values.binary_search_by(|(known, _)| known.as_ref().cmp(name));
        position.ok().map(|position| &values[position].1)
    }

    /// Returns the names and the values in the order of the names.
    pub fn values(&self) -> impl ExactSizeIterator<Item = (&str, &Value)> {
        let values = self.content.values.iter();
        values.map(|(name, value)| (name.as_ref(), value))
    }

    /// Returns the identifier of the original record.
    pub fn source(&self) -> Option<&str> {
        self.content.source.as_deref()
    }
}

/// An error in the input events.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum EventError {
    /// The id is empty.
    EmptyId {
        /// The kind of the event.
        kind: String,
        /// The entity of the event.
        entity: String,
    },
    /// The kind of the event with this id is empty.
    EmptyKind(String),
    /// The entity of the event with this id is empty.
    EmptyEntity(String),
    /// Different events have this id. All of them are invalid, because a choice between
    /// them would depend on the order of the input.
    DuplicateId(String),
}

impl EventError {
    /// Returns the errors of a single event.
    pub(crate) fn of(event: &Event) -> Vec<Self> {
        let is_empty = |name: &str| name.trim().is_empty();
        if is_empty(event.id()) {
            return vec![Self::EmptyId {
                kind: event.kind().to_owned(),
                entity: event.entity().to_owned(),
            }];
        }
        let mut errors = Vec::new();
        if is_empty(event.kind()) {
            errors.push(Self::EmptyKind(event.id().to_owned()));
        }
        if is_empty(event.entity()) {
            errors.push(Self::EmptyEntity(event.id().to_owned()));
        }
        errors
    }

    /// Returns the id of the event, or `None` if the id is empty.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::EmptyId { .. } => None,
            Self::EmptyKind(id) | Self::EmptyEntity(id) | Self::DuplicateId(id) => Some(id),
        }
    }
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyId { kind, entity } => {
                write!(f, "an event of kind `{kind}` at `{entity}` has an empty id")
            }
            Self::EmptyKind(id) => write!(f, "event `{id}` has an empty kind"),
            Self::EmptyEntity(id) => write!(f, "event `{id}` has an empty entity"),
            Self::DuplicateId(id) => write!(f, "different events have the id `{id}`"),
        }
    }
}

impl Error for EventError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_their_content_until_one_of_them_changes() {
        let event =
            Event::new("1", "down", "db", Timestamp::from_millis(0)).with_value("size", "s");
        let clone = event.clone();
        assert!(Arc::ptr_eq(&event.content, &clone.content));
        let changed = clone.with_value("size", "m").with_tag("t").with_source("r");
        assert_eq!(event.value("size"), Some(&"s".into()));
        assert!(event.tags().is_empty());
        assert_eq!(event.source(), None);
        assert_eq!(changed.value("size"), Some(&"m".into()));
    }

    #[test]
    fn values_are_sorted_and_the_last_value_of_a_name_applies() {
        let event = || Event::new("1", "down", "db", Timestamp::from_millis(0));
        let given = ["d", "b", "e", "a", "c", "b"].into_iter().zip(1..);
        let one = given.fold(event(), |event, (name, number)| {
            event.with_value(name, number.to_string())
        });
        let expected = [("a", "4"), ("b", "6"), ("c", "5"), ("d", "1"), ("e", "3")];
        let expected = expected.map(|(name, value)| (name, Value::from(value)));
        let found: Vec<_> = one.values().collect();
        assert_eq!(
            found,
            expected.each_ref().map(|(name, value)| (*name, value))
        );
        for (name, value) in &expected {
            assert_eq!(one.value(name), Some(value));
        }
        assert_eq!(one.value("f"), None);
        let other = expected.into_iter().rev();
        let other = other.fold(event(), |event, (name, value)| {
            event.with_value(name, value)
        });
        assert_eq!(one, other);
    }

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
    fn a_span_moves_a_time() {
        let time = Timestamp::from_millis(60_000);
        assert_eq!(
            time + TimeSpan::from_secs(5),
            Timestamp::from_millis(65_000)
        );
        assert_eq!(
            time - TimeSpan::from_mins(2),
            Timestamp::from_millis(-60_000)
        );
        assert_eq!(
            time + TimeSpan::from_mins(-1),
            time - TimeSpan::from_mins(1)
        );
        let [first, last] = [i64::MIN, i64::MAX].map(Timestamp::from_millis);
        assert_eq!(first - TimeSpan::from_millis(1), first);
        assert_eq!(last + TimeSpan::from_millis(1), last);
    }

    #[test]
    fn a_system_time_is_rounded_down_to_milliseconds() {
        let epoch = SystemTime::UNIX_EPOCH;
        let micros = Duration::from_micros;
        for (time, millis) in [
            (epoch, 0),
            (epoch + micros(1_999), 1),
            (epoch - micros(500), -1),
            (epoch - micros(1_000), -1),
            (epoch - micros(1_001), -2),
            (
                epoch + Duration::from_secs(1_767_607_200),
                1_767_607_200_000,
            ),
        ] {
            assert_eq!(Timestamp::from(time).as_millis(), millis);
        }
    }

    #[test]
    fn text_and_number_are_different_values() {
        let number = Number::new(1.0).map(Value::from);
        assert_ne!(Some(Value::from("1")), number);
    }

    #[test]
    fn times_are_read_and_written() {
        for (text, millis, written) in [
            ("1970-01-01T00:00:00Z", 0, "1970-01-01T00:00:00Z"),
            ("1969-12-31T23:59:59.5Z", -500, "1969-12-31T23:59:59.500Z"),
            (
                "2024-02-29t12:00:00z",
                1_709_208_000_000,
                "2024-02-29T12:00:00Z",
            ),
            (
                "2026-01-05 19:00:00.123999+09:00",
                1_767_607_200_123,
                "2026-01-05T10:00:00.123Z",
            ),
            (
                "2025-12-31T20:30:00-03:30",
                1_767_225_600_000,
                "2026-01-01T00:00:00Z",
            ),
            (
                "2016-12-31T23:59:60Z",
                1_483_228_800_000,
                "2017-01-01T00:00:00Z",
            ),
        ] {
            let time: Timestamp = text.parse().unwrap();
            assert_eq!(time.as_millis(), millis, "{text}");
            assert_eq!(time.to_string(), written);
        }
        for text in [
            "",
            "2026-01-05",
            "2026-01-05T10:00:00",
            "2026-01-05T10:00Z",
            "2026-02-29T10:00:00Z",
            "2100-02-29T10:00:00Z",
            "2026-13-01T10:00:00Z",
            "2026-00-01T10:00:00Z",
            "2026-01-00T10:00:00Z",
            "2026-01-05T24:00:00Z",
            "2026-01-05T10:60:00Z",
            "2026-01-05T10:00:61Z",
            "2026-01-05T10:00:00.Z",
            "2026-01-05T10:00:00+0900",
            "2026-01-05T10:00:00+24:00",
            "2026-01-05T10:00:00é",
            "+026-01-05T10:00:00Z",
            "2026-1-05T10:00:00Z",
        ] {
            assert_eq!(text.parse::<Timestamp>(), Err(TimestampError), "{text}");
        }
    }

    #[test]
    fn every_day_is_read_as_it_is_written() {
        for day in -719_528..2_932_897 {
            let time = Timestamp::from_millis(day * DAY + 1);
            let (year, month, of_month) = date(day);
            assert_eq!(days(year, month, of_month), day);
            if day % 97 == 0 {
                assert_eq!(time.to_string().parse(), Ok(time));
            }
        }
        for millis in [i64::MIN, i64::MAX] {
            assert!(!Timestamp::from_millis(millis).to_string().is_empty());
        }
    }

    #[test]
    fn spans_are_written_with_units() {
        for (millis, text) in [
            (0, "0s"),
            (900_000, "15m"),
            (-60_000, "-1m"),
            (93_784_005, "1d 2h 3m 4s 5ms"),
            (i64::MIN, "-106751991167d 7h 12m 55s 808ms"),
        ] {
            assert_eq!(TimeSpan::from_millis(millis).to_string(), text);
        }
    }
}
