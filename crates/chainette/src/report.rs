use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::{Event, EventError, Field, Impact, Number, Setting, Timestamp, Topology, Value};

/// The result of a run.
///
/// With the feature `serde`, the report and its parts implement `Serialize`. The result
/// has the keys of `chainette run --json`, which the [reference] describes.
///
/// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#run
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub(crate) as_of: Timestamp,
    pub(crate) settings: BTreeMap<String, Setting>,
    pub(crate) incidents: Vec<Incident>,
    pub(crate) unexplained: Vec<String>,
    pub(crate) created: Vec<Finding>,
    pub(crate) provisional: Vec<Provisional>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) excluded: Vec<Excluded>,
    pub(crate) ignored: Vec<IgnoredValue>,
    pub(crate) skipped: Vec<Skipped>,
    pub(crate) disabled: Vec<Disabled>,
    pub(crate) invalid_events: Vec<EventError>,
    pub(crate) warnings: Vec<Warning>,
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

    /// Returns the settings of the rule files with their applied values, as in
    /// [`RuleSet::settings`](crate::RuleSet::settings).
    pub fn settings(&self) -> &BTreeMap<String, Setting> {
        &self.settings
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

    /// Returns the ids of the input events that are not part of an incident, a
    /// created event or an excluded result, sorted by time. Events with a context kind are excluded.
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

    /// Returns the results that apply to the current events but are not decided yet, sorted by
    /// the time of the decision.
    ///
    /// The list contains the matches of the rules with
    /// [`Rule::provisional`](crate::Rule::provisional), and the matches that only wait for the
    /// previous rules of a group. For each base event of a group, it contains only the first
    /// of these rules. [`Report::pending`] also lists each of these matches.
    pub fn provisional(&self) -> &[Provisional] {
        &self.provisional
    }

    /// Returns the matches that are not decided yet, sorted by the time of the
    /// decision.
    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    /// Returns the results that an [`Exception`](crate::Exception) excludes, grouped by rule
    /// in the order of application. The other parts of the report do not contain them.
    pub fn excluded(&self) -> &[Excluded] {
        &self.excluded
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

    /// Returns the disabled rules, sorted by id. The other parts of the report are the same as
    /// without these rules.
    pub fn disabled(&self) -> &[Disabled] {
        &self.disabled
    }

    /// Returns the errors of the events that were excluded. The result is empty without a
    /// call of
    /// [`Correlator::skip_invalid_events`](crate::Correlator::skip_invalid_events).
    pub fn invalid_events(&self) -> &[EventError] {
        &self.invalid_events
    }

    /// Returns conditions of rules that events cannot satisfy because of their data or
    /// their entity, in the order of application.
    ///
    /// A warning does not change the result. It can indicate an error in a rule, in the
    /// topology or in the events, for which the result only contains fewer matches.
    /// Skipped rules have no warnings.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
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
    pub(crate) count: BTreeMap<String, usize>,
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
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) limits its length.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns the number of all matched events for each pattern with
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events).
    pub fn count(&self) -> &BTreeMap<String, usize> {
        &self.count
    }

    /// Returns `true` if another rule uses the created event, also for an excluded result.
    pub fn is_used(&self) -> bool {
        self.is_used
    }
}

/// A result that applies to the current events and that a later event can change.
///
/// Other rules do not use the event, and the matched events remain unexplained until the
/// rule is decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provisional {
    pub(crate) event: Event,
    pub(crate) until: Timestamp,
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) events: BTreeMap<String, Vec<String>>,
    pub(crate) count: BTreeMap<String, usize>,
}

impl Provisional {
    /// Returns the event that the rule creates if no other events occur. Its time is
    /// [`Provisional::until`], unless the rule sets it with
    /// [`Outcome::at`](crate::Outcome::at).
    pub fn event(&self) -> &Event {
        &self.event
    }

    /// Returns the time at which the match is decided. An evaluation decides the match if its
    /// events are complete up to this time.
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
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) limits its length.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns the number of all matched events for each pattern with
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events).
    pub fn count(&self) -> &BTreeMap<String, usize> {
        &self.count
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
    pub(crate) count: BTreeMap<String, usize>,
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
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) limits its length.
    pub fn events(&self) -> &BTreeMap<String, Vec<String>> {
        &self.events
    }

    /// Returns the number of all matched events for each pattern with
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events).
    pub fn count(&self) -> &BTreeMap<String, usize> {
        &self.count
    }
}

/// A result of a rule that an [`Exception`](crate::Exception) excludes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excluded {
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) reason: String,
    pub(crate) entity: String,
    pub(crate) at: Option<Timestamp>,
    pub(crate) events: Vec<String>,
    pub(crate) count: BTreeMap<String, usize>,
}

impl Excluded {
    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the reason of the exception. If several exceptions apply, the first reason in
    /// alphabetical order is returned.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Returns the entity of the created event or of the cause.
    pub fn entity(&self) -> &str {
        &self.entity
    }

    /// Returns the time of the event that provides the entity, or `None` for a cause without
    /// an event.
    pub fn at(&self) -> Option<Timestamp> {
        self.at
    }

    /// Returns the ids of the matched events, sorted by time.
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) limits their number.
    pub fn events(&self) -> &[String] {
        &self.events
    }

    /// Returns the number of all matched events for each pattern with
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events).
    pub fn count(&self) -> &BTreeMap<String, usize> {
        &self.count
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
    pub(crate) prefer_largest: Option<Preference>,
}

impl Incident {
    /// Returns the possible causes of the events, sorted by rank.
    ///
    /// The first cause is the selected cause. The rank is the number of explained
    /// input events that do not belong to a higher-ranked incident. Of two causes
    /// with the same number, a cause with an event ranks higher than a cause
    /// without an event. If causes are still equal, the largest value of
    /// [`Rule::prefer_largest`](crate::Rule::prefer_largest) decides. If the rule set defines a
    /// weight, [`Cause::weight`] replaces the number of events.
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

    /// Returns the weight of the selected cause, or `None` if the rule set defines no weight. See
    /// [`RuleSetBuilder::weight`](crate::RuleSetBuilder::weight).
    pub fn weight(&self) -> Option<Number> {
        self.selected().first()?.weight()
    }

    /// Returns the comparison that decided between equal causes, or `None` if no values were
    /// compared or all numbers were equal.
    pub fn prefer_largest(&self) -> Option<&Preference> {
        self.prefer_largest.as_ref()
    }
}

/// The comparison that decided between equal causes, see
/// [`Rule::prefer_largest`](crate::Rule::prefer_largest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preference {
    pub(crate) value: String,
    pub(crate) causes: BTreeMap<String, Number>,
}

impl Preference {
    /// Returns the name of the compared value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Returns the number of each compared cause by the id of the cause. The selected causes
    /// have the largest number.
    pub fn causes(&self) -> &BTreeMap<String, Number> {
        &self.causes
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
    pub(crate) weight: Option<Number>,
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

    /// Returns the total weight of [`Cause::events`] and of the event of the cause, or `None` if
    /// the rule set defines no weight. The number is rounded to three decimals.
    pub fn weight(&self) -> Option<Number> {
        self.weight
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
/// assert_eq!(report.skipped()[0].required_comparisons(), Some(3));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) reason: SkipReason,
    pub(crate) required_comparisons: Option<u64>,
}

/// A rule that was not evaluated because of [`Rule::disabled`](crate::Rule::disabled).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disabled {
    pub(crate) rule: String,
    pub(crate) version: u32,
}

impl Disabled {
    /// Returns the id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }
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

    /// Returns a minimum for the number of comparisons that the rule requires, or `None` if the
    /// rule depends on a skipped rule.
    ///
    /// The number is greater than the limit. The rule can require more comparisons, for example
    /// if it has more than two patterns.
    pub fn required_comparisons(&self) -> Option<u64> {
        self.required_comparisons
    }
}

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rule `{}` ", self.rule)?;
        match &self.reason {
            SkipReason::MaxComparisons(limit) => {
                let required = self.required_comparisons.unwrap_or(*limit);
                write!(
                    f,
                    "requires at least {required} comparisons, but the limit is {limit}"
                )
            }
            SkipReason::SkippedRules(rules) => {
                write!(f, "depends on skipped rules: `{}`", rules.join("`, `"))
            }
        }
    }
}

/// A possible error that causes a rule to have fewer matches than expected.
///
/// A rule has at most one warning of the same kind for each pattern and field,
/// independent of the number of events.
///
/// ```
/// use chainette::{
///     Correlator, Event, Outcome, Pattern, Limit, Rule, RuleSet, Timestamp, Topology,
///     WarningKind,
/// };
///
/// let slow = Rule::new("too-slow", Outcome::emit("too_slow", "r"))
///     .event(Pattern::one("r").kind("response").limit(Limit::on("ms").gt(500.0)));
/// let rules = RuleSet::builder().rule(slow).build()?;
/// let correlator = Correlator::new(rules, Topology::default())?;
///
/// let response = Event::new("e1", "response", "web", Timestamp::from_millis(0));
/// let report = correlator.run([response.with_value("ms", "900")], Timestamp::from_millis(0))?;
///
/// assert_eq!(report.created(), []);
/// assert_eq!(report.warnings()[0].kind(), &WarningKind::TextValue("ms".to_owned()));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) pattern: Option<String>,
    pub(crate) kind: WarningKind,
    pub(crate) events: usize,
    pub(crate) first_event: String,
}

/// The kind of a [`Warning`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WarningKind {
    /// The rule requires a link of the entity, and the topology does not contain the entity.
    /// The variant contains the entity of the first event.
    UnknownEntity(String),
    /// The rule requires a number for the value with this name, and the events contain a
    /// text.
    TextValue(String),
    /// None of the events has a value for this field, or none of their entities belongs to a
    /// group of this kind. For a value of
    /// [`Outcome::keep`](crate::Outcome::keep), the events are the created events.
    MissingField(Field),
    /// A relation compares a number with a text of the same form, such as `7` and `"7"`.
    /// They are not equal.
    MixedTypes {
        /// The name of the value.
        name: String,
        /// The value of the first event with a number.
        value: String,
    },
    /// Several rules of [`RuleSetBuilder::unique_match`](crate::RuleSetBuilder::unique_match)
    /// have a result for the same event. The variant contains the ids of these rules in the
    /// order of the group.
    MultipleMatches(Vec<String>),
}

impl Warning {
    /// Returns the id of the rule. For [`WarningKind::MultipleMatches`], this is the first of the
    /// rules.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Returns the version of the rule.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// Returns the name of the pattern, or `None` if the warning refers to a relation, to the
    /// created event or to several rules.
    pub fn pattern(&self) -> Option<&str> {
        self.pattern.as_deref()
    }

    /// Returns the kind of the warning.
    pub fn kind(&self) -> &WarningKind {
        &self.kind
    }

    /// Returns the number of affected events.
    pub fn events(&self) -> usize {
        self.events
    }

    /// Returns the id of the first affected event.
    pub fn first_event(&self) -> &str {
        &self.first_event
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            WarningKind::MultipleMatches(rules) => write!(f, "rules `{}`", rules.join("`, `")),
            _ => write!(f, "rule `{}`", self.rule),
        }?;
        if let Some(pattern) = &self.pattern {
            write!(f, ", entry `{pattern}`")?;
        }
        f.write_str(": ")?;
        match &self.kind {
            WarningKind::UnknownEntity(entity) => {
                write!(f, "the topology does not contain the entity `{entity}`")
            }
            WarningKind::TextValue(name) => {
                write!(f, "the value `{name}` is a text instead of a number")
            }
            WarningKind::MissingField(Field::Group(kind)) => {
                write!(f, "no entity belongs to a group of kind `{kind}`")
            }
            WarningKind::MissingField(field) if self.pattern.is_none() => {
                write!(f, "no matched event has the {field}, which `keep` contains")
            }
            WarningKind::MissingField(Field::Tag) => f.write_str("no event has a tag"),
            WarningKind::MissingField(field) => write!(f, "no event has the {field}"),
            WarningKind::MixedTypes { name, value } => {
                write!(
                    f,
                    "the value `{name}` contains `{value}` as a number and as a text"
                )
            }
            WarningKind::MultipleMatches(_) => {
                f.write_str("several rules of `unique_match` match the same event")
            }
        }?;
        match self.events {
            1 => write!(f, " (event `{}`)", self.first_event),
            events => write!(f, " ({events} events, first `{}`)", self.first_event),
        }
    }
}
