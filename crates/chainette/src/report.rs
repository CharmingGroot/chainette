use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::{Event, EventError, Field, Impact, Timestamp, Topology, Value};

/// The result of a run.
///
/// With the feature `serde`, the report and its parts implement `Serialize`. The result
/// has the keys of `chainette run --json`, which the [reference] describes.
///
/// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#run
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub(crate) as_of: Timestamp,
    pub(crate) incidents: Vec<Incident>,
    pub(crate) unexplained: Vec<String>,
    pub(crate) created: Vec<Finding>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) ignored: Vec<IgnoredValue>,
    pub(crate) skipped: Vec<Skipped>,
    pub(crate) invalid_events: Vec<EventError>,
    pub(crate) impacts: BTreeMap<String, Impact>,
}

impl Report {
    /// Adds the impact of a failure for the entity of each selected cause. The topology
    /// is usually the one of [`Correlator::topology`](crate::Correlator::topology).
    ///
    /// The impacts are calculated separately, because each entity requires a traversal of
    /// the topology. The report contains no impacts if the topology does not define an
    /// impact, as reported by [`Topology::defines_impact`].
    pub fn with_impacts(mut self, topology: &Topology) -> Self {
        self.impacts.clear();
        if topology.defines_impact() {
            let causes = self.incidents.iter().flat_map(Incident::selected);
            let entities: BTreeSet<&str> = causes.map(Cause::entity).collect();
            let impact = |entity: &str| Some((entity.to_owned(), topology.impact_of(entity)?));
            self.impacts = entities.into_iter().filter_map(impact).collect();
        }
        self
    }

    /// Returns the time up to which the events were complete.
    pub fn as_of(&self) -> Timestamp {
        self.as_of
    }

    /// Returns the impacts by entity. The result is empty without a call of
    /// [`Report::with_impacts`].
    pub fn impacts(&self) -> &BTreeMap<String, Impact> {
        &self.impacts
    }

    /// Returns the incidents, sorted by the time of their first event.
    pub fn incidents(&self) -> &[Incident] {
        &self.incidents
    }

    /// Returns the ids of the input events that are not part of an incident or a
    /// created event, sorted by time. Events with a context kind are excluded.
    pub fn unexplained(&self) -> &[String] {
        &self.unexplained
    }

    /// Returns the created events that are not used by another rule, in the
    /// order of [`Report::created`].
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.created.iter().filter(|finding| !finding.is_used)
    }

    /// Returns all created events. The events are grouped by rule in the order
    /// of application, and sorted by time within each rule.
    pub fn created(&self) -> &[Finding] {
        &self.created
    }

    /// Returns the matches that are not decided yet, sorted by the time of the
    /// decision.
    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    /// Returns the values excluded by
    /// [`RuleSetBuilder::ignore_above`](crate::RuleSetBuilder::ignore_above).
    pub fn ignored(&self) -> &[IgnoredValue] {
        &self.ignored
    }

    /// Returns the rules without a result, in the order of application. The other
    /// parts of the report contain no events, links or pending matches of these
    /// rules.
    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    /// Returns the errors of the events that were excluded. The result is empty without a
    /// call of
    /// [`Correlator::skip_invalid_events`](crate::Correlator::skip_invalid_events).
    pub fn invalid_events(&self) -> &[EventError] {
        &self.invalid_events
    }
}

/// An event created by a rule, with the matched events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub(crate) event: Event,
    pub(crate) decided_at: Timestamp,
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) events: BTreeMap<String, Vec<String>>,
    pub(crate) is_used: bool,
}

impl Finding {
    /// Returns the created event.
    ///
    /// The id consists of the rule id and the ids of the events that identify the
    /// result, such as `paid-twice#p4`. An event that is not part of the result does not
    /// change the id. The [reference] describes the composition of the id.
    ///
    /// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md#ids-of-results
    pub fn event(&self) -> &Event {
        &self.event
    }

    /// Returns the time at which all conditions of the rule were satisfied. The time of
    /// the created event is earlier if the rule sets it with [`Outcome::at`].
    ///
    /// [`Outcome::at`]: crate::Outcome::at
    pub fn decided_at(&self) -> Timestamp {
        self.decided_at
    }

    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the ids of the matched events for each pattern name, sorted by
    /// time. The list is empty for an absent event.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns `true` if another rule uses the created event.
    pub fn is_used(&self) -> bool {
        self.is_used
    }
}

/// A match of a rule that depends on events after the time of the evaluation.
///
/// The rule matches at [`Pending::until`] if no other events occur. A later event can
/// prevent the match or become part of it. Examples are the occurrence of an absent
/// event, and a value that changes the comparison with a group.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pending {
    pub(crate) until: Timestamp,
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) events: BTreeMap<String, Vec<String>>,
}

impl Pending {
    /// Returns the time at which the match is decided. An evaluation decides the
    /// match if its events are complete up to this time.
    pub fn until(&self) -> Timestamp {
        self.until
    }

    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the ids of the matched events for each pattern name, sorted by
    /// time. The list is empty for an absent event.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }
}

/// Events with a common cause.
///
/// Each explained event belongs to one incident. If several causes explain the
/// same event, the cause that explains the most events is selected.
///
/// ```
/// use chainette::{
///     Correlator, Count, Event, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit, TimeSpan,
///     Timestamp, Topology,
/// };
///
/// let slow_users = Rule::new("disk-peak-slows-users", Outcome::cause("peak"))
///     .event(Pattern::one("peak").kind("disk_peak"))
///     .event(Pattern::many("slow", Count::at_least(1)).kind("slow_response"))
///     .relate(Relation::linked("uses", "slow", "peak"))
///     .time(TimeLimit::new("peak", "slow", TimeSpan::from_mins(10)));
/// let rules = RuleSet::builder().rule(slow_users).build()?;
/// let topology = Topology::builder().link("web", "uses", "db").build()?;
///
/// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
/// let events = [
///     Event::new("e1", "disk_peak", "db", minute(0)),
///     Event::new("e2", "slow_response", "web", minute(3)),
/// ];
/// let report = Correlator::new(rules, topology)?.run(events, minute(60))?;
///
/// let incident = &report.incidents()[0];
/// assert_eq!(incident.causes()[0].id(), "e1");
/// assert_eq!(incident.events(), ["e2"]);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incident {
    pub(crate) causes: Vec<Cause>,
    pub(crate) tied: usize,
    pub(crate) events: Vec<String>,
    pub(crate) links: Vec<Link>,
}

impl Incident {
    /// Returns the possible causes of the events, sorted by rank.
    ///
    /// The first cause is the selected cause. The rank is the number of explained
    /// input events that do not belong to a higher-ranked incident. Of two causes
    /// with the same number, a cause with an event ranks higher than a cause
    /// without an event.
    pub fn causes(&self) -> &[Cause] {
        &self.causes
    }

    /// Returns the selected causes. The result contains several causes if they
    /// have the same rank.
    pub fn selected(&self) -> &[Cause] {
        &self.causes[..self.tied]
    }

    /// Returns `true` if several causes have the highest rank.
    pub fn is_tied(&self) -> bool {
        self.tied > 1
    }

    /// Returns the ids of the explained input events, sorted by time. The result
    /// does not contain the selected cause.
    pub fn events(&self) -> &[String] {
        &self.events
    }

    /// Returns the links to the events of the incident, sorted by the time of the
    /// explained event. The links from a cause to an event form the path between
    /// them.
    pub fn links(&self) -> &[Link] {
        &self.links
    }
}

/// A possible cause of an incident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) entity: String,
    pub(crate) at: Option<Timestamp>,
    pub(crate) events: Vec<String>,
}

impl Cause {
    /// Returns the id of the event. For a cause without an event, the id consists
    /// of the kind, the entity and the id of the first explained event, such as
    /// `device_down@switch-1#u3`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the kind of the event, or the expected kind for a cause without an
    /// event.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Returns the entity.
    pub fn entity(&self) -> &str {
        &self.entity
    }

    /// Returns the time of the event, or `None` for a cause without an event.
    pub fn at(&self) -> Option<Timestamp> {
        self.at
    }

    /// Returns `true` if the entity did not send an event.
    pub fn is_silent(&self) -> bool {
        self.at.is_none()
    }

    /// Returns the ids of the events in this incident that the cause explains,
    /// sorted by time.
    pub fn events(&self) -> &[String] {
        &self.events
    }
}

/// A causal link created by a rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub(crate) effect: String,
    pub(crate) cause: String,
    pub(crate) rule: String,
    pub(crate) version: u32,
}

impl Link {
    /// Returns the id of the cause.
    pub fn cause(&self) -> &str {
        &self.cause
    }

    /// Returns the id of the explained event.
    pub fn effect(&self) -> &str {
        &self.effect
    }

    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }
}

/// A value excluded by
/// [`RuleSetBuilder::ignore_above`](crate::RuleSetBuilder::ignore_above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredValue {
    pub(crate) field: Field,
    pub(crate) value: Value,
    pub(crate) events: usize,
}

impl IgnoredValue {
    /// Returns the field.
    pub fn field(&self) -> &Field {
        &self.field
    }

    /// Returns the value.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Returns the number of input events with this value.
    pub fn events(&self) -> usize {
        self.events
    }
}

/// A rule without a result, because its evaluation was not completed.
///
/// ```
/// use chainette::{
///     Correlator, Count, Event, Field, Outcome, Pattern, Relation, Rule, RuleSet, SkipReason,
///     TimeSpan, Timestamp, Topology,
/// };
///
/// let paid_twice = Rule::new("paid-twice", Outcome::emit("double_charge", "p"))
///     .event(
///         Pattern::many("p", Count::at_least(2).within(TimeSpan::from_mins(10))).kind("paid"),
///     )
///     .relate(Relation::same(Field::value("order"), ["p"]));
/// let rules = RuleSet::builder().rule(paid_twice).build()?;
/// let correlator = Correlator::new(rules, Topology::default())?.with_max_comparisons(2);
///
/// let events = ["p1", "p2", "p3"].map(|id| {
///     Event::new(id, "paid", "shop", Timestamp::from_millis(0)).with_value("order", "A7")
/// });
/// let report = correlator.run(events, Timestamp::from_millis(60_000))?;
///
/// assert_eq!(report.created(), []);
/// assert_eq!(report.skipped()[0].rule(), "paid-twice");
/// assert_eq!(report.skipped()[0].reason(), &SkipReason::MaxComparisons(2));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) reason: SkipReason,
}

/// The reason why a rule was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SkipReason {
    /// The rule requires more comparisons than this limit, which is set by
    /// [`Correlator::with_max_comparisons`](crate::Correlator::with_max_comparisons).
    MaxComparisons(u64),
    /// The rule uses the events of these skipped rules.
    SkippedRules(Vec<String>),
}

impl Skipped {
    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the reason.
    pub fn reason(&self) -> &SkipReason {
        &self.reason
    }
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rule `{}` ", self.rule)?;
        match &self.reason {
            SkipReason::MaxComparisons(limit) => {
                write!(f, "requires more than {limit} comparisons")
            }
            SkipReason::SkippedRules(rules) => {
                write!(f, "depends on skipped rules: `{}`", rules.join("`, `"))
            }
        }
    }
}
