//! Differences between the reports of two evaluations.

mod continued;
mod report_file;

use std::collections::HashSet;
use std::error::Error;
use std::fmt;

use crate::Timestamp;
use continued::{Inputs, Item, Numbers, Pairs, Steps};
pub use report_file::ReportFile;
use report_file::{ExcludedEntry, IncidentEntry, ResultEntry, RuleEntry};

/// The differences between two reports.
///
/// A result continues a previous result of the same rule if both have the same id or common
/// input events, or if a result of the current report contains input events of both. The
/// [reference] describes the conditions and their order.
///
/// ```
/// use chainette::{
///     Correlator, Diff, Event, Outcome, Pattern, Relation, RemovalReason, ReportFile, Rule,
///     RuleSet, TimeLimit, TimeSpan, Timestamp, Topology,
/// };
///
/// let failed = Rule::new("not-finished", Outcome::emit("not_finished", "start"))
///     .event(Pattern::one("start").kind("started"))
///     .event(Pattern::none("end").kind("ended"))
///     .relate(Relation::same(chainette::Field::Entity, ["start", "end"]))
///     .time(TimeLimit::new("start", "end", TimeSpan::from_mins(10)));
/// let rules = RuleSet::builder().rule(failed).build()?;
/// let correlator = Correlator::new(rules, Topology::default())?;
///
/// let minute = |minute: i64| Timestamp::from_millis(minute * 60_000);
/// let start = Event::new("e1", "started", "job-1", minute(0));
/// let end = Event::new("e2", "ended", "job-1", minute(5));
///
/// let previous = correlator.run([start.clone()], minute(20))?;
/// let current = correlator.run([start, end], minute(30))?;
/// let diff = Diff::new(&ReportFile::from(&previous), &ReportFile::from(&current))?;
///
/// let removed = &diff.results().removed()[0];
/// assert_eq!(removed.id(), "not-finished#e1");
/// assert_eq!(removed.reason(), &RemovalReason::NotMatched);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#diff
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub(crate) results: Differences,
    pub(crate) incidents: Differences,
}

/// The results or the incidents of two reports, divided by their difference.
///
/// The id of an incident is the id of its first cause.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Differences {
    pub(crate) added: Vec<String>,
    pub(crate) changed: Vec<Changed>,
    pub(crate) unchanged: Vec<String>,
    pub(crate) removed: Vec<Removed>,
}

/// A result or an incident that continues a previous one with a difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub(crate) previous: String,
    pub(crate) current: String,
    pub(crate) parts: Vec<ChangedPart>,
}

/// A part of a result or of an incident. The text form is the name of the part in the output of
/// `chainette diff --json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChangedPart {
    /// The id.
    Id,
    /// The version of the rule.
    Version,
    /// The kind of the created event.
    Kind,
    /// The entity of the created event.
    Entity,
    /// The time of the created event.
    At,
    /// The values of the created event.
    Values,
    /// The matched events of a result, or the explained events of an incident.
    Events,
    /// Whether the result is decided or provisional.
    Decided,
    /// The time at which the conditions of a created event were satisfied.
    DecidedAt,
    /// The time at which a provisional result is decided.
    Until,
    /// Whether another rule uses the created event.
    Used,
    /// The possible causes of an incident.
    Causes,
    /// The number of causes with the highest rank.
    Tied,
    /// The links of an incident.
    Links,
}

/// A previous result or incident that no current one continues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub(crate) id: String,
    pub(crate) reason: RemovalReason,
}

/// The reason why the current report does not contain a previous result. If several reasons
/// apply, the first one in the order `Disabled`, `Skipped`, `Excluded`, `MissingEvents` is
/// selected.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemovalReason {
    /// The events no longer satisfy the rule, or they are part of another result that continues
    /// a different previous result.
    NotMatched,
    /// The current report does not contain the input events with these ids.
    ///
    /// A report does not list an event with a kind in `context` if no result contains it. Such
    /// an event is therefore also missing if it is part of the input.
    MissingEvents(Vec<String>),
    /// An exception with this reason applies.
    Excluded(String),
    /// The rule was skipped. For an incident, one of its rules was skipped.
    Skipped,
    /// The rule is disabled. For an incident, one of its rules is disabled.
    Disabled,
}

/// Two reports cannot be compared.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiffError {
    /// The events of the previous report are complete up to a later time than the events of
    /// the current report.
    LaterPrevious {
        /// The time of the previous report.
        previous: Timestamp,
        /// The time of the current report.
        current: Timestamp,
    },
    /// The reports have so many results with the same events that the memory for their
    /// connections would not be limited.
    TooManyEvents,
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LaterPrevious { previous, current } => write!(
                f,
                "`as_of` of the previous report is {previous}, which is later than {current} of \
                 the current report"
            ),
            Self::TooManyEvents => {
                f.write_str("the reports contain too many results with the same events")
            }
        }
    }
}

impl Error for DiffError {}

impl Diff {
    /// Returns the differences between a previous and a current report.
    ///
    /// Two reports with the same time are accepted, for example to determine the effect of a
    /// changed rule on the same events.
    pub fn new(previous: &ReportFile, current: &ReportFile) -> Result<Self, DiffError> {
        if previous.as_of > current.as_of {
            return Err(DiffError::LaterPrevious {
                previous: previous.as_of.0,
                current: current.as_of.0,
            });
        }
        let mut steps = Steps::new(previous, current);
        let mut numbers = Numbers::default();
        let previous = Side::of(previous, &mut numbers, &mut steps)?;
        let current = Side::of(current, &mut numbers, &mut steps)?;
        Ok(Self {
            results: results(&previous, &current, &numbers, &mut steps)?,
            incidents: incidents(&previous, &current, &numbers, &mut steps)?,
        })
    }

    /// Returns the differences between the created and provisional results.
    pub fn results(&self) -> &Differences {
        &self.results
    }

    /// Returns the differences between the incidents.
    pub fn incidents(&self) -> &Differences {
        &self.incidents
    }
}

impl Differences {
    /// Returns the current ids without a previous result, in the order of the current report.
    pub fn added(&self) -> &[String] {
        &self.added
    }

    /// Returns the continued results with a difference, in the order of the current report.
    pub fn changed(&self) -> &[Changed] {
        &self.changed
    }

    /// Returns the ids of the continued results without a difference, in the order of the
    /// current report.
    pub fn unchanged(&self) -> &[String] {
        &self.unchanged
    }

    /// Returns the previous results that are not continued, in the order of the previous
    /// report.
    pub fn removed(&self) -> &[Removed] {
        &self.removed
    }
}

impl Changed {
    /// Returns the id in the previous report.
    pub fn previous(&self) -> &str {
        &self.previous
    }

    /// Returns the id in the current report.
    pub fn current(&self) -> &str {
        &self.current
    }

    /// Returns the parts with a difference.
    pub fn parts(&self) -> &[ChangedPart] {
        &self.parts
    }
}

impl Removed {
    /// Returns the id in the previous report.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the reason.
    pub fn reason(&self) -> &RemovalReason {
        &self.reason
    }
}

impl fmt::Display for ChangedPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Id => "id",
            Self::Version => "version",
            Self::Kind => "kind",
            Self::Entity => "entity",
            Self::At => "at",
            Self::Values => "values",
            Self::Events => "events",
            Self::Decided => "decided",
            Self::DecidedAt => "decided_at",
            Self::Until => "until",
            Self::Used => "used",
            Self::Causes => "causes",
            Self::Tied => "tied",
            Self::Links => "links",
        })
    }
}

impl fmt::Display for RemovalReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMatched => f.write_str("the events no longer satisfy the rule"),
            Self::MissingEvents(events) => {
                write!(
                    f,
                    "the current report does not contain {}",
                    events.join(", ")
                )
            }
            Self::Excluded(reason) => write!(f, "an exception applies: {reason}"),
            Self::Skipped => f.write_str("the rule was skipped"),
            Self::Disabled => f.write_str("the rule is disabled"),
        }
    }
}

/// A report with the input events of its parts.
struct Side<'a> {
    report: &'a ReportFile,
    results: Vec<Vec<u32>>,
    incidents: Vec<Vec<u32>>,
    excluded: Vec<Vec<u32>>,
}

impl<'a> Side<'a> {
    fn of(
        report: &'a ReportFile,
        numbers: &mut Numbers<'a>,
        steps: &mut Steps,
    ) -> Result<Self, DiffError> {
        let inputs = Inputs::of(report, numbers, steps)?;
        let mut incidents = Vec::new();
        for incident in &report.incidents {
            let causes = incident.causes.iter().take(incident.tied);
            let causes = causes.filter(|cause| cause.at.is_some());
            let events = incident.events.iter().chain(causes.map(|cause| &cause.id));
            incidents.push(inputs.expand(events, numbers, steps)?);
        }
        let mut excluded = Vec::new();
        for result in &report.excluded {
            excluded.push(inputs.expand(&result.events, numbers, steps)?);
        }
        Ok(Self {
            report,
            results: inputs.of,
            incidents,
            excluded,
        })
    }

    /// Returns the created and then the provisional results.
    fn results(&self) -> Vec<&'a ResultEntry> {
        let report = self.report;
        report.created.iter().chain(&report.provisional).collect()
    }

    fn result_items(&self) -> Vec<Item<'_>> {
        let results = self.results().into_iter().zip(&self.results);
        let items = results.map(|(result, inputs)| Item {
            id: &result.event.id,
            rule: &result.rule,
            entity: &result.event.entity,
            at: Some(result.event.at.0),
            inputs,
        });
        items.collect()
    }

    fn incident_items(&self) -> Vec<Item<'_>> {
        let incidents = self.report.incidents.iter().zip(&self.incidents);
        let items = incidents.map(|(incident, inputs)| Item {
            id: incident.id(),
            rule: "",
            entity: "",
            at: None,
            inputs,
        });
        items.collect()
    }

    fn excluded_items(&self) -> Vec<Item<'_>> {
        let excluded = self.report.excluded.iter().zip(&self.excluded);
        let items = excluded.map(|(result, inputs)| Item {
            id: "",
            rule: &result.rule,
            entity: &result.entity,
            at: None,
            inputs,
        });
        items.collect()
    }

    /// Returns the reason why none of the results of these rules is part of the report.
    fn without_result(&self, rules: &[&str]) -> Option<RemovalReason> {
        let contains = |entries: &[RuleEntry]| {
            let mut entries = entries.iter();
            entries.any(|entry| rules.contains(&entry.rule.as_str()))
        };
        if contains(&self.report.disabled) {
            Some(RemovalReason::Disabled)
        } else {
            contains(&self.report.skipped).then_some(RemovalReason::Skipped)
        }
    }

    /// Returns the ids of all events that the report contains.
    fn events(&self) -> HashSet<&'a str> {
        let report = self.report;
        let results = self.results().into_iter().map(|result| &result.from);
        let matched = results.chain(report.pending.iter().map(|pending| &pending.from));
        let incidents = report.incidents.iter().flat_map(|incident| {
            let causes = incident.causes.iter().map(|cause| &cause.id);
            incident.events.iter().chain(causes)
        });
        let excluded = report.excluded.iter().flat_map(|result| &result.events);
        let events = matched.flat_map(|from| from.values().flatten());
        let events = events.chain(incidents).chain(excluded);
        events
            .chain(&report.unexplained)
            .map(String::as_str)
            .collect()
    }
}

fn results(
    previous: &Side<'_>,
    current: &Side<'_>,
    numbers: &Numbers<'_>,
    steps: &mut Steps,
) -> Result<Differences, DiffError> {
    let (before, after) = (previous.result_items(), current.result_items());
    let mut pairs = Pairs::new(&before, &after, false);
    pairs.connect_ids();
    pairs.connect_common(steps)?;
    pairs.connect_through(&current.results, steps)?;

    let removed: Vec<Item<'_>> = pairs.removed().collect();
    let excluded = current.excluded_items();
    let mut exceptions = Pairs::new(&removed, &excluded, true);
    exceptions.connect_common(steps)?;
    exceptions.connect_through(&current.results, steps)?;
    let reasons = removed.iter().zip(&exceptions.of).map(|(item, excluded)| {
        let excluded = excluded.map(|index| &current.report.excluded[index]);
        (current.without_result(&[item.rule]), excluded)
    });
    let removed = with_reasons(&removed, reasons.collect(), current, numbers);

    let (results, currents) = (previous.results(), current.results());
    let decided = [previous, current].map(|side| side.report.created.len());
    Ok(differences(&pairs, removed, |before, after| {
        let is_decided = [before < decided[0], after < decided[1]];
        result_parts(results[before], currents[after], is_decided)
    }))
}

fn incidents(
    previous: &Side<'_>,
    current: &Side<'_>,
    numbers: &Numbers<'_>,
    steps: &mut Steps,
) -> Result<Differences, DiffError> {
    let (before, after) = (previous.incident_items(), current.incident_items());
    let mut pairs = Pairs::new(&before, &after, false);
    pairs.connect_common(steps)?;

    let open = (0..before.len()).filter(|&index| pairs.of[index].is_none());
    let rules: Vec<Vec<&str>> = open
        .map(|index| previous.report.incidents[index].rules())
        .collect();
    let removed: Vec<Item<'_>> = pairs.removed().collect();
    let by_rule = removed.iter().zip(&rules).enumerate();
    let by_rule: Vec<(usize, Item<'_>)> = by_rule
        .flat_map(|(index, (item, rules))| {
            rules
                .iter()
                .map(move |&rule| (index, Item { rule, ..*item }))
        })
        .collect();
    let items: Vec<Item<'_>> = by_rule.iter().map(|(_, item)| *item).collect();
    let excluded = current.excluded_items();
    let mut exceptions = Pairs::new(&items, &excluded, true);
    exceptions.connect_common(steps)?;
    let mut reasons: Vec<Reasons<'_>> = rules
        .iter()
        .map(|rules| (current.without_result(rules), None))
        .collect();
    for (&(index, _), excluded) in by_rule.iter().zip(&exceptions.of) {
        let excluded = excluded.map(|index| &current.report.excluded[index]);
        reasons[index].1 = reasons[index].1.or(excluded);
    }
    let removed = with_reasons(&removed, reasons, current, numbers);

    let sides = [previous, current].map(|side| &side.report.incidents);
    Ok(differences(&pairs, removed, |before, after| {
        incident_parts(&sides[0][before], &sides[1][after])
    }))
}

/// The reason why a rule has no result, and the excluded result that continues a removed item.
type Reasons<'a> = (Option<RemovalReason>, Option<&'a ExcludedEntry>);

fn with_reasons(
    removed: &[Item<'_>],
    reasons: Vec<Reasons<'_>>,
    current: &Side<'_>,
    numbers: &Numbers<'_>,
) -> Vec<Removed> {
    let events = if removed.is_empty() {
        HashSet::new()
    } else {
        current.events()
    };
    let removed = removed.iter().zip(reasons);
    let removed = removed.map(|(item, (without_result, excluded))| {
        let reason = if let Some(reason) = without_result {
            reason
        } else if let Some(excluded) = excluded {
            RemovalReason::Excluded(excluded.reason.clone())
        } else {
            let ids = item.inputs.iter().map(|&number| numbers.id(number));
            let mut missing: Vec<&str> = ids.filter(|id| !events.contains(id)).collect();
            missing.sort_unstable();
            if missing.is_empty() {
                RemovalReason::NotMatched
            } else {
                RemovalReason::MissingEvents(missing.into_iter().map(str::to_owned).collect())
            }
        };
        Removed {
            id: item.id.to_owned(),
            reason,
        }
    });
    removed.collect()
}

/// `parts` returns the changed parts of a previous and a current item.
fn differences(
    pairs: &Pairs<'_>,
    removed: Vec<Removed>,
    parts: impl Fn(usize, usize) -> Vec<ChangedPart>,
) -> Differences {
    let mut found = Differences {
        removed,
        ..Differences::default()
    };
    for (after, (item, before)) in pairs.current.iter().zip(pairs.previous_of()).enumerate() {
        let id = item.id.to_owned();
        let Some(before) = before else {
            found.added.push(id);
            continue;
        };
        let previous = pairs.previous[before].id;
        let mut parts = parts(before, after);
        if previous != id {
            parts.insert(0, ChangedPart::Id);
        }
        if parts.is_empty() {
            found.unchanged.push(id);
        } else {
            found.changed.push(Changed {
                previous: previous.to_owned(),
                current: id,
                parts,
            });
        }
    }
    found
}

fn result_parts(
    previous: &ResultEntry,
    current: &ResultEntry,
    is_decided: [bool; 2],
) -> Vec<ChangedPart> {
    let (event, other) = (&previous.event, &current.event);
    let is_used = [previous, current].map(|result| result.used.unwrap_or_default());
    let parts = [
        (
            ChangedPart::Version,
            differ(previous.version, current.version),
        ),
        (ChangedPart::Kind, event.kind != other.kind),
        (ChangedPart::Entity, event.entity != other.entity),
        (ChangedPart::At, event.at != other.at),
        (ChangedPart::Values, event.values != other.values),
        (
            ChangedPart::Events,
            (&previous.from, &previous.count) != (&current.from, &current.count),
        ),
        (ChangedPart::Decided, is_decided[0] != is_decided[1]),
        (
            ChangedPart::DecidedAt,
            differ(previous.decided_at, current.decided_at),
        ),
        (ChangedPart::Until, differ(previous.until, current.until)),
        (ChangedPart::Used, is_used[0] != is_used[1]),
    ];
    changed(parts)
}

fn incident_parts(previous: &IncidentEntry, current: &IncidentEntry) -> Vec<ChangedPart> {
    changed([
        (ChangedPart::Causes, previous.causes != current.causes),
        (ChangedPart::Tied, previous.tied != current.tied),
        (ChangedPart::Events, previous.events != current.events),
        (ChangedPart::Links, previous.links != current.links),
    ])
}

fn changed(parts: impl IntoIterator<Item = (ChangedPart, bool)>) -> Vec<ChangedPart> {
    let parts = parts.into_iter();
    parts
        .filter_map(|(part, is_changed)| is_changed.then_some(part))
        .collect()
}

/// A value that is unknown in one of the reports is not a difference.
fn differ<T: PartialEq>(previous: Option<T>, current: Option<T>) -> bool {
    previous.is_some() && current.is_some() && previous != current
}
