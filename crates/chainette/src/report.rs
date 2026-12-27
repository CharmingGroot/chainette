use std::collections::BTreeMap;

use crate::{Event, Field, Timestamp, Value};

/// The result of a run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub(crate) incidents: Vec<Incident>,
    pub(crate) unexplained: Vec<String>,
    pub(crate) created: Vec<Finding>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) ignored: Vec<IgnoredValue>,
}

impl Report {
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
}

/// An event created by a rule, with the matched events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub(crate) event: Event,
    pub(crate) rule: String,
    pub(crate) version: u32,
    pub(crate) events: BTreeMap<String, Vec<String>>,
    pub(crate) is_used: bool,
}

impl Finding {
    /// Returns the created event.
    ///
    /// The id consists of the rule id and a number, such as `paid-twice#1`. The
    /// id is not stable between runs with different events.
    pub fn event(&self) -> &Event {
        &self.event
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
    /// of the kind, the entity and a number, such as `device_down@switch-1#1`.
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
