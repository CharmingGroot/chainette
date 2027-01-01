mod check;
mod error;
mod exception;
mod functions;
mod order;
mod period;
mod setting;
mod value;
mod weight;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use error::{RuleError, RuleProblem};
pub(crate) use exception::Base;
pub use exception::Exception;
pub use functions::Functions;
pub(crate) use period::Period;
pub use setting::Setting;
pub use value::{EventSum, EventValue, Operator, Tolerance};
pub(crate) use weight::Thousandths;
pub use weight::Weight;

use crate::{Errors, Event, TimeSpan, Timestamp, Topology, Value};

/// A field used to compare or count events.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Field {
    /// The entity where the event occurred.
    Entity,
    /// The groups of this kind that contain the entity of the event. Two events
    /// match if their entities have a common group.
    Group(String),
    /// The kind of the event.
    Kind,
    /// The tags of the event. Two events match if they have a common tag.
    Tag,
    /// The value with this name. Events without the value do not match.
    Value(String),
}

impl Field {
    /// Creates a field for the groups of this kind.
    pub fn group(kind: impl Into<String>) -> Self {
        Self::Group(kind.into())
    }

    /// Creates a field for the value with this name.
    pub fn value(name: impl Into<String>) -> Self {
        Self::Value(name.into())
    }
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Entity => f.write_str("entity"),
            Self::Group(kind) => write!(f, "group `{kind}`"),
            Self::Kind => f.write_str("kind"),
            Self::Tag => f.write_str("tag"),
            Self::Value(name) => write!(f, "value `{name}`"),
        }
    }
}

/// The lower and the upper bound of a number. The second field is `true` if the
/// range includes the bound.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Range {
    pub(crate) above: Option<(f64, bool)>,
    pub(crate) below: Option<(f64, bool)>,
}

/// Numeric bounds for the value with a given name. Events without a numeric
/// value do not match.
#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub(crate) value: String,
    pub(crate) range: Range,
    pub(crate) peers: Option<Peers>,
}

impl Limit {
    /// Creates a limit without bounds for the value with this name.
    pub fn on(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            range: Range::default(),
            peers: None,
        }
    }

    /// Requires a number greater than `bound`.
    pub fn gt(mut self, bound: f64) -> Self {
        self.range.above = Some((bound, false));
        self
    }

    /// Requires a number greater than or equal to `bound`.
    pub fn gte(mut self, bound: f64) -> Self {
        self.range.above = Some((bound, true));
        self
    }

    /// Requires a number less than `bound`.
    pub fn lt(mut self, bound: f64) -> Self {
        self.range.below = Some((bound, false));
        self
    }

    /// Requires a number less than or equal to `bound`.
    pub fn lte(mut self, bound: f64) -> Self {
        self.range.below = Some((bound, true));
        self
    }

    /// Also compares the number with the median of the other members of a group.
    pub fn peers(mut self, peers: Peers) -> Self {
        self.peers = Some(peers);
        self
    }
}

/// A comparison of a number with the median of the other members of a group. The
/// bounds apply to the ratio of the number to the median.
///
/// Each member is represented by its number that is closest in time to the event.
/// The number is taken from an event of the same kind that has the tags of the
/// pattern. The comparison is evaluated after the time span has passed.
#[derive(Debug, Clone, PartialEq)]
pub struct Peers {
    pub(crate) group: String,
    pub(crate) at_least: u32,
    pub(crate) within: TimeSpan,
    pub(crate) ratio: Range,
}

impl Peers {
    /// Creates a comparison with the members of a group of this kind. Requires
    /// numbers of at least `at_least` other members, each at most `within` before
    /// or after the event.
    pub fn new(group: impl Into<String>, at_least: u32, within: TimeSpan) -> Self {
        Self {
            group: group.into(),
            at_least,
            within,
            ratio: Range::default(),
        }
    }

    /// Requires a ratio greater than `ratio`.
    pub fn gt(mut self, ratio: f64) -> Self {
        self.ratio.above = Some((ratio, false));
        self
    }

    /// Requires a ratio greater than or equal to `ratio`.
    pub fn gte(mut self, ratio: f64) -> Self {
        self.ratio.above = Some((ratio, true));
        self
    }

    /// Requires a ratio less than `ratio`.
    pub fn lt(mut self, ratio: f64) -> Self {
        self.ratio.below = Some((ratio, false));
        self
    }

    /// Requires a ratio less than or equal to `ratio`.
    pub fn lte(mut self, ratio: f64) -> Self {
        self.ratio.below = Some((ratio, true));
        self
    }
}

/// The minimum sum of a value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sum {
    pub(crate) value: String,
    pub(crate) at_least: f64,
}

/// The minimum number of events for a pattern, with optional minimum sums.
#[derive(Debug, Clone, PartialEq)]
pub struct Count {
    pub(crate) at_least: u32,
    pub(crate) distinct: Option<Field>,
    pub(crate) sums: Vec<Sum>,
    pub(crate) within: Option<TimeSpan>,
}

impl Count {
    /// Requires at least `count` events.
    pub fn at_least(count: u32) -> Self {
        Self {
            at_least: count,
            distinct: None,
            sums: Vec::new(),
            within: None,
        }
    }

    /// Counts the distinct values of a field instead of the events. If the
    /// pattern lists tags, only the listed tags are counted.
    pub fn distinct(mut self, field: Field) -> Self {
        self.distinct = Some(field);
        self
    }

    /// Also requires the sum of a numeric value to reach `at_least`, which must be
    /// positive. Events without the number are excluded. Events with the same
    /// source and the same number are added once.
    pub fn sum(mut self, value: impl Into<String>, at_least: f64) -> Self {
        self.sums.push(Sum {
            value: value.into(),
            at_least,
        });
        self
    }

    /// Requires the count and the sums to be reached within `span`.
    pub fn within(mut self, span: TimeSpan) -> Self {
        self.within = Some(span);
        self
    }
}

/// The number of events that a pattern matches.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Quantity {
    /// A single event. The rule is evaluated for each matching event.
    One,
    /// All matching events, if the minimum number and the minimum sums are reached.
    Many(Count),
    /// The absence of a matching event.
    None,
}

/// A named selection of events within a rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub(crate) name: String,
    pub(crate) kinds: BTreeSet<String>,
    pub(crate) tags: BTreeSet<String>,
    pub(crate) limits: Vec<Limit>,
    pub(crate) quantity: Quantity,
    pub(crate) silent: bool,
    pub(crate) once: bool,
    pub(crate) max_listed_events: Option<u32>,
}

impl Pattern {
    fn new(name: impl Into<String>, quantity: Quantity) -> Self {
        Self {
            name: name.into(),
            kinds: BTreeSet::new(),
            tags: BTreeSet::new(),
            limits: Vec::new(),
            quantity,
            silent: false,
            once: false,
            max_listed_events: None,
        }
    }

    /// Creates a pattern for a single event.
    pub fn one(name: impl Into<String>) -> Self {
        Self::new(name, Quantity::One)
    }

    /// Creates a pattern for several events.
    pub fn many(name: impl Into<String>, count: Count) -> Self {
        Self::new(name, Quantity::Many(count))
    }

    /// Creates a pattern for the absence of an event.
    pub fn none(name: impl Into<String>) -> Self {
        Self::new(name, Quantity::None)
    }

    /// Accepts events of this kind. With several kinds, an event must have one
    /// of them.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kinds.insert(kind.into());
        self
    }

    /// Accepts events with this tag. With several tags, an event must have at
    /// least one of them. If the pattern also has a kind, an event must match
    /// both.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.insert(tag.into());
        self
    }

    /// Adds a numeric limit. An event must satisfy all limits.
    pub fn limit(mut self, limit: Limit) -> Self {
        self.limits.push(limit);
        self
    }

    /// Includes entities without a matching event. This setting is valid only
    /// for the cause of a rule.
    pub fn or_silent(mut self) -> Self {
        self.silent = true;
        self
    }

    /// Limits the number of events of the pattern that a result lists. This setting requires a
    /// count and [`Outcome::Emit`].
    ///
    /// The earliest events are listed, and [`Finding::count`](crate::Finding::count) returns the
    /// number of all events. The other events are still part of the result: they are not
    /// unexplained, and a rule that uses the created event refers to all of them. The setting does
    /// not change which results a rule has.
    ///
    /// If many events of one entity occur within the time limits, the memory and the number of
    /// comparisons no longer grow with the square of their number. The [reference] describes the
    /// rules to which this applies.
    ///
    /// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md#max_listed_events
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Count, Event, Field, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit,
    ///     TimeSpan, Timestamp, Topology,
    /// };
    ///
    /// let jams = Rule::new("repeated-jam", Outcome::emit("unstable_press", "first").at("first"))
    ///     .event(Pattern::one("first").kind("jam"))
    ///     .event(Pattern::many("more", Count::at_least(3)).kind("jam").max_listed_events(2))
    ///     .relate(Relation::same(Field::Entity, ["first", "more"]))
    ///     .time(TimeLimit::new("first", "more", TimeSpan::from_mins(10)));
    /// let correlator = Correlator::new(RuleSet::builder().rule(jams).build()?, Topology::default())?;
    ///
    /// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
    /// let events = (0..5).map(|i| Event::new(format!("j{i}"), "jam", "press-1", minute(i)));
    /// let report = correlator.run(events, minute(60))?;
    ///
    /// let first = &report.created()[0];
    /// assert_eq!(first.events()["more"], ["j1", "j2"]);
    /// assert_eq!(first.count()["more"], 4);
    /// assert!(report.unexplained().is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn max_listed_events(mut self, events: u32) -> Self {
        self.max_listed_events = Some(events);
        self
    }

    /// Uses each event of the pattern for at most one match of the rule. The pattern must
    /// select a single event, and the cause of the rule must have an event.
    ///
    /// If several matches contain the event, the match that is decided first has priority. Of
    /// matches that are decided at the same time, the match with the shortest time between its
    /// events has priority, followed by the match with the earlier events.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Event, Outcome, Pattern, Rule, RuleSet, TimeLimit, TimeSpan, Timestamp,
    ///     Topology,
    /// };
    ///
    /// let run = Rule::new("job-run", Outcome::emit("job_run", "start"))
    ///     .event(Pattern::one("start").kind("started"))
    ///     .event(Pattern::one("end").kind("completed").once())
    ///     .time(TimeLimit::new("start", "end", TimeSpan::from_hours(1)));
    /// let correlator = Correlator::new(RuleSet::builder().rule(run).build()?, Topology::default())?;
    ///
    /// let event = |id, kind, minute: i64| {
    ///     Event::new(id, kind, "job-1", Timestamp::from_millis(minute * 60_000))
    /// };
    /// let events = [event("a", "started", 0), event("b", "started", 1), event("c", "completed", 2)];
    /// let report = correlator.run(events, Timestamp::from_millis(7_200_000))?;
    /// let created: Vec<&str> = report.created().iter().map(|one| one.event().id()).collect();
    /// assert_eq!(created, ["job-run#b+c"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn once(mut self) -> Self {
        self.once = true;
        self
    }
}

/// A relation between the events of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Relation {
    /// The events have a common value for a field.
    Same {
        /// The field to compare.
        field: Field,
        /// The pattern names. A single name groups the events of the pattern.
        of: Vec<String>,
    },
    /// The events have no common value for a field. Events without a value do not
    /// match.
    Different {
        /// The field to compare.
        field: Field,
        /// The pattern names. The events of each pattern are compared with the events
        /// of the other patterns. At most one pattern can have a count or be absent.
        of: Vec<String>,
    },
    /// Each event has at least one value of a field in common with each event of the
    /// other patterns.
    Shared {
        /// The field to compare.
        field: Field,
        /// The pattern names. The events of each pattern are compared with the events
        /// of the other patterns. At most one pattern can have a count or be absent.
        of: Vec<String>,
    },
    /// The entity of one event is reachable from the entity of another event.
    Linked {
        /// The kind of the links.
        kind: String,
        /// The pattern at the start of the path.
        from: String,
        /// The pattern at the end of the path.
        to: String,
        /// The maximum number of links.
        hops: u32,
    },
    /// The entity of `to` is unreachable from all origins if the entity of
    /// `from` fails.
    CutOff {
        /// The kind of the links.
        kind: String,
        /// The pattern at the failed entity.
        from: String,
        /// The pattern at the unreachable entity.
        to: String,
    },
    /// The numbers of two events satisfy a comparison. Events without a number for the value do
    /// not match. [`EventValue`] creates the relation.
    #[non_exhaustive]
    Value {
        /// The number on the left side of the operator.
        first: EventValue,
        /// The operator.
        operator: Operator,
        /// The number on the right side of the operator. At most one of the two patterns can
        /// have a count or be absent.
        second: EventValue,
        /// The accepted difference.
        tolerance: Option<Tolerance>,
    },
    /// The sum of the numbers of several events and the number of another event satisfy a
    /// comparison. Events without a number for the value do not match. [`EventSum`] creates the
    /// relation.
    #[non_exhaustive]
    Sum {
        /// The sum on the left side of the operator. The pattern requires a count without a time
        /// span.
        first: EventSum,
        /// The operator.
        operator: Operator,
        /// The number on the right side of the operator. The pattern has a single event.
        second: EventValue,
        /// The accepted difference.
        tolerance: Option<Tolerance>,
    },
    /// A function of [`Functions`] returns `true` for the events.
    Function {
        /// The name of the function.
        name: String,
        /// The pattern names, in the order in which the function receives the
        /// events. At most one pattern can have a count or be absent.
        of: Vec<String>,
    },
}

impl Relation {
    /// Returns the field that the relation compares.
    pub(crate) fn field(&self) -> Option<&Field> {
        match self {
            Self::Same { field, .. }
            | Self::Different { field, .. }
            | Self::Shared { field, .. } => Some(field),
            _ => None,
        }
    }

    /// Requires a common value of `field` for all patterns in `of`.
    pub fn same<S: Into<String>>(field: Field, of: impl IntoIterator<Item = S>) -> Self {
        Self::Same {
            field,
            of: of.into_iter().map(Into::into).collect(),
        }
    }

    /// Requires different values of `field` for the patterns in `of`. An event of one
    /// pattern has no value in common with an event of another pattern.
    pub fn different<S: Into<String>>(field: Field, of: impl IntoIterator<Item = S>) -> Self {
        Self::Different {
            field,
            of: of.into_iter().map(Into::into).collect(),
        }
    }

    /// Requires at least one common value of `field` for each two patterns in `of`. In
    /// contrast to [`Relation::same`], the events of a count can have different values in
    /// common with the other event. An event without a value has no value in common with
    /// other events.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Count, Event, Field, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit,
    ///     TimeSpan, Timestamp, Topology,
    /// };
    ///
    /// let topology = Topology::builder()
    ///     .member("line", "line-1", "press-1")
    ///     .member("line", "line-1", "press-2")
    ///     .member("line", "line-2", "press-1")
    ///     .member("line", "line-2", "press-3")
    ///     .build()?;
    /// let rule = Rule::new("neighbors", Outcome::emit("neighbors_slow", "jam"))
    ///     .event(Pattern::one("jam").kind("jam"))
    ///     .event(Pattern::many("slow", Count::at_least(2)).kind("slow"))
    ///     .relate(Relation::shared(Field::group("line"), ["jam", "slow"]))
    ///     .time(TimeLimit::new("jam", "slow", TimeSpan::from_mins(5)));
    /// let rules = RuleSet::builder().rule(rule).build()?;
    ///
    /// let event = |id: &str, kind: &str, entity: &str, minute: i64| {
    ///     Event::new(id, kind, entity, Timestamp::from_millis(minute * 60_000))
    /// };
    /// let events = [
    ///     event("e1", "jam", "press-1", 0),
    ///     event("e2", "slow", "press-2", 1),
    ///     event("e3", "slow", "press-3", 2),
    /// ];
    /// let report = Correlator::new(rules, topology)?.run(events, Timestamp::from_millis(600_000))?;
    /// assert_eq!(report.created()[0].events()["slow"], ["e2", "e3"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn shared<S: Into<String>>(field: Field, of: impl IntoIterator<Item = S>) -> Self {
        Self::Shared {
            field,
            of: of.into_iter().map(Into::into).collect(),
        }
    }

    /// Requires that the function `name` returns `true` for the events of the
    /// patterns in `of`. For a pattern with a count or an absent event, the function
    /// is called for each event separately and selects the events of the pattern.
    pub fn function<S: Into<String>>(
        name: impl Into<String>,
        of: impl IntoIterator<Item = S>,
    ) -> Self {
        Self::Function {
            name: name.into(),
            of: of.into_iter().map(Into::into).collect(),
        }
    }

    /// Requires a link of this kind from the entity of `from` to the entity of
    /// `to`.
    pub fn linked(kind: impl Into<String>, from: impl Into<String>, to: impl Into<String>) -> Self {
        Self::linked_within(kind, from, to, 1)
    }

    /// Requires a path of at most `hops` links of this kind from the entity of
    /// `from` to the entity of `to`.
    pub fn linked_within(
        kind: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        hops: u32,
    ) -> Self {
        Self::Linked {
            kind: kind.into(),
            from: from.into(),
            to: to.into(),
            hops,
        }
    }

    /// Requires that the entity of `to` is unreachable from all origins if the
    /// entity of `from` fails.
    pub fn cut_off(
        kind: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        Self::CutOff {
            kind: kind.into(),
            from: from.into(),
            to: to.into(),
        }
    }
}

/// The minimum share of the related entities that have an event of the counted pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Share {
    pub(crate) relation: Relation,
    /// The minimum is `part` divided by `of`. A percentage is a part of 100.
    pub(crate) part: u32,
    pub(crate) of: u32,
}

impl Share {
    /// Returns the minimum number of entities, given the number of all related entities.
    pub(crate) fn of_total(&self, total: usize) -> usize {
        let part = (total as u64).saturating_mul(self.part.into());
        let part = part.div_ceil(self.of.into());
        usize::try_from(part).unwrap_or(usize::MAX)
    }

    /// Returns the names of the patterns in the relation.
    pub(crate) fn names(&self) -> Vec<&String> {
        match &self.relation {
            Relation::Same { of, .. } => of.iter().collect(),
            Relation::Linked { from, to, .. } => vec![from, to],
            _ => Vec::new(),
        }
    }
}

/// A limit for the time between two events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeLimit {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) min: TimeSpan,
    pub(crate) max: TimeSpan,
}

impl TimeLimit {
    /// Requires `to` to occur between zero and `max` after `from`.
    pub fn new(from: impl Into<String>, to: impl Into<String>, max: TimeSpan) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            min: TimeSpan::ZERO,
            max,
        }
    }

    /// Sets the minimum time from `from` to `to`. A negative value accepts `to`
    /// before `from`.
    pub fn min(mut self, min: TimeSpan) -> Self {
        self.min = min;
        self
    }
}

/// The result of a matching rule.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// Defines the event of this pattern as the cause of the other events.
    Cause(String),
    /// Creates an event for other rules.
    Emit {
        /// The kind of the created event.
        kind: String,
        /// The pattern that provides the entity. With several events, the
        /// latest event is used.
        entity: String,
        /// The pattern that provides the time. `None` stands for the time at which all
        /// conditions were satisfied.
        at: Option<String>,
        /// The names of the values to copy from the matched events.
        keep: BTreeSet<String>,
    },
}

impl Outcome {
    /// Defines the event of the pattern `name` as the cause of the other events.
    pub fn cause(name: impl Into<String>) -> Self {
        Self::Cause(name.into())
    }

    /// Creates an event of the given kind at the entity of the pattern `entity`.
    pub fn emit(kind: impl Into<String>, entity: impl Into<String>) -> Self {
        Self::Emit {
            kind: kind.into(),
            entity: entity.into(),
            at: None,
            keep: BTreeSet::new(),
        }
    }

    /// Sets the time of the created event to the time of the event of the pattern `name`,
    /// which must have a single event. The default is the time at which all conditions
    /// were satisfied. This setting has no effect for a cause.
    pub fn at(mut self, name: impl Into<String>) -> Self {
        if let Self::Emit { at, .. } = &mut self {
            *at = Some(name.into());
        }
        self
    }

    /// Copies a value to the created event. This setting has no effect for a
    /// cause.
    pub fn keep(mut self, value: impl Into<String>) -> Self {
        if let Self::Emit { keep, .. } = &mut self {
            keep.insert(value.into());
        }
        self
    }
}

/// A correlation rule. [`RuleSetBuilder::build`] validates the rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub(crate) id: String,
    pub(crate) version: u32,
    pub(crate) patterns: Vec<Pattern>,
    pub(crate) relations: Vec<Relation>,
    /// The minimum percentages for some of the relations.
    pub(crate) shares: Vec<Share>,
    pub(crate) times: Vec<TimeLimit>,
    pub(crate) outcome: Outcome,
    /// The name of the value that is compared if several causes are equal.
    pub(crate) prefer_largest: Option<String>,
    pub(crate) is_provisional: bool,
    is_enabled: bool,
    /// The period of the events of the base pattern.
    pub(crate) valid: Period,
}

impl Rule {
    /// Creates a rule without patterns.
    pub fn new(id: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            id: id.into(),
            version: 1,
            patterns: Vec::new(),
            relations: Vec::new(),
            shares: Vec::new(),
            times: Vec::new(),
            outcome,
            prefer_largest: None,
            is_provisional: false,
            is_enabled: true,
            valid: Period::default(),
        }
    }

    /// Sets the version, which is included in each result. The default is 1.
    pub fn with_version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    /// Includes matches in [`Report::provisional`](crate::Report::provisional) that a later
    /// event can still prevent. This setting requires [`Outcome::Emit`].
    ///
    /// Without this setting, a match is included only if it waits for the previous rules of
    /// its group. A rule that matches because time has passed does not require the setting.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Event, Outcome, Pattern, Rule, RuleSet, TimeLimit, TimeSpan, Timestamp,
    ///     Topology,
    /// };
    ///
    /// let aborted = Rule::new("aborted", Outcome::emit("aborted_job", "a").at("a"))
    ///     .event(Pattern::one("a").kind("job_aborted"))
    ///     .event(Pattern::none("c").kind("job_completed"))
    ///     .time(TimeLimit::new("a", "c", TimeSpan::from_mins(60)))
    ///     .provisional();
    /// let rules = RuleSet::builder().rule(aborted).build()?;
    /// let correlator = Correlator::new(rules, Topology::default())?;
    ///
    /// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
    /// let abort = Event::new("e1", "job_aborted", "server-1", minute(0));
    /// let report = correlator.run([abort.clone()], minute(5))?;
    /// assert_eq!(report.created(), []);
    /// assert_eq!(report.provisional()[0].event().kind(), "aborted_job");
    /// assert_eq!(report.provisional()[0].until(), minute(60));
    ///
    /// let report = correlator.run([abort], minute(60))?;
    /// assert_eq!(report.created().len(), 1);
    /// assert_eq!(report.provisional(), []);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn provisional(mut self) -> Self {
        self.is_provisional = true;
        self
    }

    /// Selects the cause with the largest number in this value if several causes explain the same
    /// number of events. This setting requires [`Outcome::Cause`].
    ///
    /// Causes with the same largest number remain tied. All causes remain tied if one of them has
    /// no event or no number in this value, or if not all rules that link these causes to events
    /// name the same value. The numbers are compared without a unit.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Count, Event, Number, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit,
    ///     TimeSpan, Timestamp, Topology,
    /// };
    ///
    /// let stops_line = Rule::new("overheating-stops-line", Outcome::cause("machine"))
    ///     .event(Pattern::one("machine").kind("overheated"))
    ///     .event(Pattern::many("stop", Count::at_least(1)).kind("line_stopped"))
    ///     .relate(Relation::linked("feeds", "machine", "stop"))
    ///     .time(TimeLimit::new("machine", "stop", TimeSpan::from_mins(10)))
    ///     .prefer_largest("degrees_over_limit");
    /// let rules = RuleSet::builder().rule(stops_line).build()?;
    /// let topology = Topology::builder()
    ///     .link("press-1", "feeds", "line-a")
    ///     .link("press-2", "feeds", "line-a")
    ///     .build()?;
    ///
    /// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
    /// let overheated = |id: &str, press: &str, degrees: f64| {
    ///     let degrees = Number::new(degrees).expect("a finite number");
    ///     Event::new(id, "overheated", press, minute(0)).with_value("degrees_over_limit", degrees)
    /// };
    /// let events = [
    ///     overheated("e1", "press-1", 2.0),
    ///     overheated("e2", "press-2", 45.0),
    ///     Event::new("e3", "line_stopped", "line-a", minute(4)),
    /// ];
    /// let report = Correlator::new(rules, topology)?.run(events, minute(60))?;
    ///
    /// let incident = &report.incidents()[0];
    /// assert_eq!(incident.selected().len(), 1);
    /// assert_eq!(incident.selected()[0].entity(), "press-2");
    /// assert_eq!(incident.prefer_largest().unwrap().value(), "degrees_over_limit");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn prefer_largest(mut self, value: impl Into<String>) -> Self {
        self.prefer_largest = Some(value.into());
        self
    }

    /// Disables the rule. A disabled rule is validated, but it has no results, and the other
    /// rules are evaluated as if the rule set did not contain it. [`RuleSet::disabled`] and
    /// [`Report::disabled`](crate::Report::disabled) list the disabled rules.
    ///
    /// ```
    /// use chainette::{Correlator, Event, Outcome, Pattern, Rule, RuleSet, Timestamp, Topology};
    ///
    /// let rule = |id: &str| {
    ///     Rule::new(id, Outcome::emit("disk_full", "d")).event(Pattern::one("d").kind("no_space"))
    /// };
    /// let rules = [rule("old").disabled(), rule("new")];
    /// let rules = RuleSet::builder().first_match(rules).build()?;
    /// assert_eq!(rules.disabled()[0].id(), "old");
    ///
    /// let at = Timestamp::from_millis(0);
    /// let event = Event::new("e1", "no_space", "db-1", at);
    /// let report = Correlator::new(rules, Topology::default())?.run([event], at)?;
    /// assert_eq!(report.created()[0].rule(), "new");
    /// assert_eq!(report.disabled()[0].rule(), "old");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn disabled(mut self) -> Self {
        self.is_enabled = false;
        self
    }

    /// Limits the rule to events that occurred at or after this time.
    ///
    /// The limit applies to the pattern that provides the entity of the created event, or to
    /// the cause. This pattern only selects events of the period. A repeated run with the same
    /// events therefore has the same result. For a cause without an event, the time of the
    /// first explained event is used.
    pub fn valid_from(mut self, from: Timestamp) -> Self {
        self.valid.from = Some(from);
        self
    }

    /// Limits the rule to events that occurred before this time. The limit applies to the same
    /// events as [`Rule::valid_from`].
    pub fn valid_until(mut self, until: Timestamp) -> Self {
        self.valid.until = Some(until);
        self
    }

    /// Adds a pattern.
    pub fn event(mut self, pattern: Pattern) -> Self {
        self.patterns.push(pattern);
        self
    }

    /// Adds a relation. All relations must be satisfied.
    pub fn relate(mut self, relation: Relation) -> Self {
        self.relations.push(relation);
        self
    }

    /// Adds a relation that at least `percent` percent of the related entities must satisfy.
    ///
    /// The relation is [`Relation::Linked`] or [`Relation::Same`] with a [`Field::Group`], and it
    /// refers to exactly one pattern with a count. For a link relation, the related entities are
    /// all entities that are linked to the entity of the other pattern. For a group, they are all
    /// members of the group. Entities without an event are included. `percent` is between 1 and
    /// 100.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Count, Event, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit, TimeSpan,
    ///     Timestamp, Topology,
    /// };
    ///
    /// let rule = Rule::new("voltage-drop-stops-machines", Outcome::cause("drop"))
    ///     .event(Pattern::one("drop").kind("voltage_drop"))
    ///     .event(Pattern::many("stop", Count::at_least(1)).kind("machine_stopped"))
    ///     .relate_min_percent(Relation::linked("feeds", "drop", "stop"), 50)
    ///     .time(TimeLimit::new("drop", "stop", TimeSpan::from_mins(5)));
    /// let rules = RuleSet::builder().rule(rule).build()?;
    /// let topology = Topology::builder()
    ///     .link("power-a", "feeds", "press-1")
    ///     .link("power-a", "feeds", "press-2")
    ///     .link("power-b", "feeds", "saw-1")
    ///     .link("power-b", "feeds", "saw-2")
    ///     .link("power-b", "feeds", "saw-3")
    ///     .build()?;
    ///
    /// let event = |id: &str, kind: &str, entity: &str, minute: i64| {
    ///     Event::new(id, kind, entity, Timestamp::from_millis(minute * 60_000))
    /// };
    /// let events = [
    ///     event("e1", "voltage_drop", "power-a", 0),
    ///     event("e2", "voltage_drop", "power-b", 0),
    ///     event("e3", "machine_stopped", "press-1", 1),
    ///     event("e4", "machine_stopped", "saw-1", 1),
    /// ];
    /// let report = Correlator::new(rules, topology)?.run(events, Timestamp::from_millis(600_000))?;
    /// assert_eq!(report.incidents().len(), 1);
    /// assert_eq!(report.incidents()[0].selected()[0].entity(), "power-a");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn relate_min_percent(mut self, relation: Relation, percent: u32) -> Self {
        self.shares.push(Share {
            relation: relation.clone(),
            part: percent,
            of: 100,
        });
        self.relate(relation)
    }

    /// Adds a time limit. All time limits must be satisfied.
    pub fn time(mut self, limit: TimeLimit) -> Self {
        self.times.push(limit);
        self
    }

    /// Returns the id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the version.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns `false` if the rule is disabled.
    pub fn is_enabled(&self) -> bool {
        self.is_enabled
    }

    /// Returns `true` if the cause of the rule can be an entity without an event.
    pub fn accepts_silent_cause(&self) -> bool {
        self.patterns.iter().any(|pattern| pattern.silent)
    }

    /// Returns the fields whose values are compared for equality.
    pub(crate) fn compared_fields(&self) -> impl Iterator<Item = &Field> {
        let distinct = self
            .patterns
            .iter()
            .filter_map(|pattern| match &pattern.quantity {
                Quantity::Many(count) => count.distinct.as_ref(),
                _ => None,
            });
        self.relations
            .iter()
            .filter_map(Relation::field)
            .chain(distinct)
    }

    /// Returns the names of the values that the rule requires as numbers.
    pub(crate) fn numeric_values(&self) -> impl Iterator<Item = &str> {
        let limits = self.patterns.iter().flat_map(|pattern| &pattern.limits);
        let sums = self
            .patterns
            .iter()
            .filter_map(|pattern| match &pattern.quantity {
                Quantity::Many(count) => Some(&count.sums),
                _ => None,
            });
        let related = self.relations.iter().filter_map(|relation| match relation {
            Relation::Value { first, second, .. } => Some([&first.value, &second.value]),
            Relation::Sum { first, second, .. } => Some([&first.value, &second.value]),
            _ => None,
        });
        let names = limits.map(|limit| &limit.value);
        let names = names.chain(sums.flatten().map(|sum| &sum.value));
        let names = names.chain(related.flatten()).chain(&self.prefer_largest);
        names.map(String::as_str)
    }

    /// Returns `true` if the rule creates events that `user` selects.
    pub(crate) fn creates_for(&self, user: &Self) -> bool {
        match &self.outcome {
            Outcome::Emit { kind, .. } => user.patterns.iter().any(|of| of.kinds.contains(kind)),
            Outcome::Cause(_) => false,
        }
    }

    /// Returns the name of the pattern that provides the entity of the created event, or of
    /// the cause.
    pub(crate) fn base(&self) -> &String {
        let (Outcome::Emit { entity: name, .. } | Outcome::Cause(name)) = &self.outcome;
        name
    }

    /// Returns the period of the events that the pattern can select.
    pub(crate) fn period_of(&self, pattern: &Pattern) -> Period {
        if pattern.name == *self.base() {
            self.valid
        } else {
            Period::default()
        }
    }

    pub(crate) fn without_period(&self) -> Self {
        Self {
            valid: Period::default(),
            ..self.clone()
        }
    }

    pub(crate) fn pattern(&self, name: &str) -> Option<&Pattern> {
        self.patterns.iter().find(|pattern| pattern.name == name)
    }
}

/// A validated set of rules.
///
/// A rule set is immutable. Use [`RuleSet::builder`] to create one.
///
/// ```
/// use chainette::{Count, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit, TimeSpan};
///
/// let overheats = Rule::new("coolant-loss-overheats", Outcome::cause("loss"))
///     .event(Pattern::one("loss").kind("coolant_pressure_low"))
///     .event(Pattern::many("hot", Count::at_least(1)).kind("spindle_overheat"))
///     .relate(Relation::linked("supplies", "loss", "hot"))
///     .time(TimeLimit::new("loss", "hot", TimeSpan::from_mins(15)));
/// let rules = RuleSet::builder().rule(overheats).build()?;
/// assert_eq!(rules.rules()[0].id(), "coolant-loss-overheats");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
    /// The position of each rule in `rules`, by id.
    positions: BTreeMap<String, usize>,
    disabled: Vec<Rule>,
    /// The ids of the previous rules for each rule of a group.
    previous: BTreeMap<String, Vec<String>>,
    /// The ids of the rules of each group with [`RuleSetBuilder::unique_match`].
    unique: BTreeSet<Vec<String>>,
    context: BTreeSet<String>,
    pub(crate) ignored: BTreeMap<Field, BTreeSet<Value>>,
    pub(crate) ignored_above: BTreeMap<Field, u32>,
    exceptions: BTreeSet<Exception>,
    pub(crate) weights: BTreeMap<String, Weight>,
    pub(crate) functions: Functions,
    pub(crate) settings: BTreeMap<String, Setting>,
}

impl RuleSet {
    /// Creates an empty builder.
    pub fn builder() -> RuleSetBuilder {
        RuleSetBuilder::default()
    }

    /// Returns the rules in the order of application. A rule follows the rules
    /// that create its events and the previous rules of its group. Independent rules
    /// are sorted by id. Disabled rules are not included.
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Returns the rule with this id. Disabled rules are not included.
    pub(crate) fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.get(*self.positions.get(id)?)
    }

    /// Returns the disabled rules, sorted by id.
    pub fn disabled(&self) -> &[Rule] {
        &self.disabled
    }

    /// Returns the settings of the rule files with their applied values. The result is empty
    /// for rules that were not read from files.
    pub fn settings(&self) -> &BTreeMap<String, Setting> {
        &self.settings
    }

    /// Returns for each rule the number of first rules that contain all rules that create its
    /// events.
    pub(crate) fn creators_end(&self) -> Vec<usize> {
        let mut ends: BTreeMap<&str, usize> = BTreeMap::new();
        for (position, rule) in self.rules.iter().enumerate() {
            if let Outcome::Emit { kind, .. } = &rule.outcome {
                ends.insert(kind, position + 1);
            }
        }
        let end = |rule: &Rule| {
            let kinds = rule.patterns.iter().flat_map(|pattern| &pattern.kinds);
            let ends = kinds.filter_map(|kind| ends.get(kind.as_str()));
            ends.copied().max().unwrap_or(0)
        };
        self.rules.iter().map(end).collect()
    }

    /// Returns the previous rules of the group that contains the rule.
    pub(crate) fn previous(&self, rule: &Rule) -> impl Iterator<Item = &Rule> {
        let ids = self.previous.get(&rule.id).into_iter().flatten();
        ids.filter_map(|id| self.rule(id))
    }

    /// Returns the ids of the rules of each group in which at most one rule is expected to
    /// match a base event.
    pub(crate) fn unique(&self) -> impl Iterator<Item = &[String]> {
        self.unique.iter().map(Vec::as_slice)
    }

    /// Returns the exceptions that can apply to the rule.
    pub(crate) fn exceptions(&self, rule: &Rule) -> impl Iterator<Item = &Exception> {
        let exceptions = self.exceptions.iter();
        exceptions.filter(|exception| exception.can_apply_to(rule))
    }

    /// Returns the first exception that applies to all events or causes in `of`.
    pub(crate) fn exception<'a, B: Into<Base<'a>>>(
        &self,
        rule: &Rule,
        of: impl IntoIterator<Item = B>,
    ) -> Option<&Exception> {
        let mut exceptions = self.exceptions(rule).peekable();
        exceptions.peek()?;
        let of: Vec<Base<'a>> = of.into_iter().map(Into::into).collect();
        exceptions.find(|exception| of.iter().all(|base| exception.includes(base)))
    }

    /// Returns the weight of each event, or `None` if the rule set defines no weight.
    pub(crate) fn weights(&self, events: &[Event]) -> Option<Vec<Thousandths>> {
        let weight = |event: &Event| {
            let weight = self.weights.get(event.kind());
            weight.map_or(weight::DEFAULT, |weight| weight.of(event))
        };
        (!self.weights.is_empty()).then(|| events.iter().map(weight).collect())
    }

    /// Returns `true` if events of this kind do not require an explanation.
    pub fn is_context(&self, kind: &str) -> bool {
        self.context.contains(kind)
    }

    /// Returns an error if the rules refer to link kinds or group kinds that
    /// the topology does not contain.
    pub fn check_topology(&self, topology: &Topology) -> Result<(), Errors<RuleError>> {
        Errors::check(
            self.rules
                .iter()
                .chain(&self.disabled)
                .flat_map(|rule| check::topology(rule, topology))
                .collect(),
        )
    }
}

/// A builder for [`RuleSet`].
#[derive(Debug, Clone, Default)]
pub struct RuleSetBuilder {
    rules: Vec<Rule>,
    /// The ids of the rules of each group.
    groups: Vec<Vec<String>>,
    /// The ids of the rules of each group with [`RuleSetBuilder::unique_match`].
    unique: BTreeSet<Vec<String>>,
    context: BTreeSet<String>,
    ignored: BTreeMap<Field, BTreeSet<Value>>,
    ignored_above: BTreeMap<Field, u32>,
    exceptions: BTreeSet<Exception>,
    weights: Vec<(String, Weight)>,
    functions: Functions,
}

impl RuleSetBuilder {
    /// Sets the functions for [`Relation::Function`].
    pub fn functions(mut self, functions: Functions) -> Self {
        self.functions = functions;
        self
    }

    /// Adds a rule.
    pub fn rule(mut self, rule: Rule) -> Self {
        self.rules.push(rule);
        self
    }

    /// Adds an ordered group of rules. For each base event, only the first rule with a match
    /// creates events. The base event is the event that provides the entity of the created
    /// event.
    ///
    /// Each rule of the group requires [`Outcome::Emit`] with the entity of a pattern with a
    /// single event. A match of a rule is pending until the previous rules can no longer
    /// match the base event. [`Report::provisional`](crate::Report::provisional) contains the
    /// match in this time.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Event, Limit, Outcome, Pattern, Rule, RuleSet, Timestamp, Topology,
    /// };
    ///
    /// let job = || Pattern::one("job").kind("job_done");
    /// let short = Rule::new("short", Outcome::emit("short_job", "job"))
    ///     .event(job().limit(Limit::on("minutes").lt(10.0)));
    /// let other = Rule::new("other", Outcome::emit("long_job", "job")).event(job());
    /// let rules = RuleSet::builder().first_match([short, other]).build()?;
    ///
    /// let at = Timestamp::from_millis(0);
    /// let event = Event::new("j1", "job_done", "server-1", at)
    ///     .with_value("minutes", chainette::Number::new(5.0).unwrap());
    /// let report = Correlator::new(rules, Topology::default())?.run([event], at)?;
    /// assert_eq!(report.created().len(), 1);
    /// assert_eq!(report.created()[0].rule(), "short");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn first_match(mut self, rules: impl IntoIterator<Item = Rule>) -> Self {
        let ids = self.add_group(rules);
        self.groups.push(ids);
        self
    }

    /// Adds a group of rules of which at most one is expected to match a base event. The base
    /// event is the event that provides the entity of the created event.
    ///
    /// The results are the same as for separate rules. If several rules of the group have a
    /// result for the same base event, [`Report::warnings`](crate::Report::warnings) contains a
    /// warning of the kind
    /// [`WarningKind::MultipleMatches`](crate::WarningKind::MultipleMatches). An excluded result
    /// is also considered.
    ///
    /// Each rule of the group requires [`Outcome::Emit`] with the entity of a pattern with a
    /// single event.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Event, Limit, Number, Outcome, Pattern, Rule, RuleSet, Timestamp, Topology,
    ///     WarningKind,
    /// };
    ///
    /// let rule = |id: &str, limit: Limit| {
    ///     Rule::new(id, Outcome::emit(id, "o"))
    ///         .event(Pattern::one("o").kind("order").limit(limit))
    /// };
    /// let small = rule("small", Limit::on("amount").lte(100.0));
    /// let large = rule("large", Limit::on("amount").gte(100.0));
    /// let rules = RuleSet::builder().unique_match([small, large]).build()?;
    ///
    /// let at = Timestamp::from_millis(0);
    /// let order = Event::new("o1", "order", "shop", at)
    ///     .with_value("amount", Number::new(100.0).unwrap());
    /// let report = Correlator::new(rules, Topology::default())?.run([order], at)?;
    /// assert_eq!(report.created().len(), 2);
    /// let rules = vec!["small".to_owned(), "large".to_owned()];
    /// assert_eq!(report.warnings()[0].kind(), &WarningKind::MultipleMatches(rules));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn unique_match(mut self, rules: impl IntoIterator<Item = Rule>) -> Self {
        let ids = self.add_group(rules);
        self.unique.insert(ids);
        self
    }

    /// Adds the rules and returns their ids.
    fn add_group(&mut self, rules: impl IntoIterator<Item = Rule>) -> Vec<String> {
        let first = self.rules.len();
        self.rules.extend(rules);
        let ids = self.rules[first..].iter().map(|rule| rule.id.clone());
        ids.collect()
    }

    /// Defines an event kind as context. Events of this kind do not require an
    /// explanation.
    pub fn context(mut self, kind: impl Into<String>) -> Self {
        self.context.insert(kind.into());
        self
    }

    /// Excludes a value from [`Relation::Same`] and [`Relation::Shared`]. Use this setting for values that
    /// unrelated events have in common, such as a guest account.
    pub fn ignore(mut self, field: Field, value: impl Into<Value>) -> Self {
        self.ignored.entry(field).or_default().insert(value.into());
        self
    }

    /// Excludes each value from [`Relation::Same`] and [`Relation::Shared`] that occurs in more than
    /// `events` input events. With several limits for a field, the lowest limit
    /// applies.
    pub fn ignore_above(mut self, field: Field, events: u32) -> Self {
        let limit = self.ignored_above.entry(field).or_insert(events);
        *limit = events.min(*limit);
        self
    }

    /// Adds an exception. The results that it excludes are listed in
    /// [`Report::excluded`](crate::Report::excluded).
    pub fn exception(mut self, exception: Exception) -> Self {
        self.exceptions.insert(exception);
        self
    }

    /// Sets the weight of the events of a kind.
    ///
    /// With at least one weight, the selected cause is the cause with the largest total weight
    /// instead of the largest number of events, and the incidents are sorted by their weight.
    /// The total contains the explained input events and the event of the cause. The events of a
    /// kind without a definition have the weight 1.
    ///
    /// ```
    /// use chainette::{
    ///     Correlator, Count, Event, Field, Number, Outcome, Pattern, Relation, Rule, RuleSet,
    ///     TimeLimit, TimeSpan, Timestamp, Topology, Weight,
    /// };
    ///
    /// let delay = Rule::new("late-delivery-delays-orders", Outcome::cause("delivery"))
    ///     .event(Pattern::one("delivery").kind("delivery_late"))
    ///     .event(Pattern::many("order", Count::at_least(1)).kind("order_late"))
    ///     .relate(Relation::same(Field::Entity, ["delivery", "order"]))
    ///     .time(TimeLimit::new("delivery", "order", TimeSpan::from_days(7)));
    /// let rules = RuleSet::builder()
    ///     .rule(delay)
    ///     .weight("delivery_late", Weight::value("days_late"))
    ///     .weight("order_late", Weight::fixed(2.0))
    ///     .build()?;
    ///
    /// let event = |id: &str, kind: &str, days: f64| {
    ///     Event::new(id, kind, "shop", Timestamp::from_millis(0))
    ///         .with_value("days_late", Number::new(days).unwrap())
    /// };
    /// let events = [
    ///     event("a", "delivery_late", 1.0),
    ///     event("b", "delivery_late", 7.0),
    ///     event("c", "order_late", 7.0),
    /// ];
    /// let correlator = Correlator::new(rules, Topology::default())?;
    /// let report = correlator.run(events, Timestamp::from_millis(0))?;
    ///
    /// let incident = &report.incidents()[0];
    /// assert_eq!(incident.causes()[0].id(), "b");
    /// assert_eq!(incident.weight(), Number::new(3.0 + 2.0));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn weight(mut self, kind: impl Into<String>, weight: Weight) -> Self {
        self.weights.push((kind.into(), weight));
        self
    }

    /// Validates the rules and creates the rule set. All errors are returned
    /// together.
    pub fn build(self) -> Result<RuleSet, Errors<RuleError>> {
        let checked = |rule| check::rule(rule, &self.functions);
        let mut errors: Vec<RuleError> = self.rules.iter().flat_map(checked).collect();
        let mut previous: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for group in self.groups {
            for (position, id) in group.iter().enumerate() {
                let of_rule = previous.entry(id.clone());
                of_rule.or_insert_with(|| group[..position].to_vec());
            }
        }
        let of_groups = |rule: &&Rule| {
            let mut unique = self.unique.iter();
            previous.contains_key(&rule.id) || unique.any(|group| group.contains(&rule.id))
        };
        errors.extend(self.rules.iter().filter(of_groups).flat_map(check::group));
        let mut ids = BTreeSet::new();
        for rule in &self.rules {
            if !ids.insert(rule.id.as_str()) {
                errors.push(RuleError::new(rule, RuleProblem::DuplicateId));
            }
        }
        for exception in &self.exceptions {
            for error in exception.errors(|id| ids.contains(id)) {
                if !errors.contains(&error) {
                    errors.push(error);
                }
            }
        }
        errors.extend(check::ignored(
            &self.rules,
            &self.ignored,
            &self.ignored_above,
        ));
        errors.extend(check::weights(&self.rules, &self.weights));
        let ordered = order::by_dependency(self.rules, &previous);
        errors.extend(ordered.as_ref().err().cloned());
        Errors::check(errors)?;
        let rules = ordered.unwrap_or_default().into_iter();
        let (rules, mut disabled): (Vec<Rule>, Vec<Rule>) = rules.partition(Rule::is_enabled);
        disabled.sort_by(|a, b| a.id.cmp(&b.id));
        let rules = order::by_dependency(rules, &previous).unwrap_or_default();
        let positions = rules.iter().enumerate();
        let positions = positions.map(|(position, rule)| (rule.id.clone(), position));
        Ok(RuleSet {
            positions: positions.collect(),
            rules,
            disabled,
            previous,
            unique: self.unique,
            context: self.context,
            ignored: self.ignored,
            ignored_above: self.ignored_above,
            exceptions: self.exceptions,
            weights: self.weights.into_iter().collect(),
            functions: self.functions,
            settings: BTreeMap::new(),
        })
    }
}
