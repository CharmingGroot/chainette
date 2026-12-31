use std::collections::BTreeMap;

#[cfg(feature = "serde")]
use serde::Deserialize;

use crate::{Cause, Event, Excluded, Finding, Incident, Link, Pending, Provisional, Report};
use crate::{Timestamp, Value};

/// The parts of a [`Report`] that a [`Diff`](crate::Diff) uses.
///
/// With the feature `serde`, the type implements `Deserialize` for the output of
/// `chainette run --json`, which is also the result of serializing a [`Report`]. An application
/// can therefore store a report as JSON and use it for the next evaluation. A list that is
/// missing in the output of an earlier version is empty, and unknown keys are ignored.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub struct ReportFile {
    pub(super) as_of: Time,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) incidents: Vec<IncidentEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) created: Vec<ResultEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) provisional: Vec<ResultEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) pending: Vec<PendingEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) excluded: Vec<ExcludedEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) unexplained: Vec<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) skipped: Vec<RuleEntry>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) disabled: Vec<RuleEntry>,
}

pub(super) type Matched = BTreeMap<String, Vec<String>>;

/// A created event or a provisional result.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct ResultEntry {
    pub(super) rule: String,
    pub(super) version: Option<u32>,
    pub(super) event: CreatedEntry,
    pub(super) decided_at: Option<Time>,
    pub(super) until: Option<Time>,
    pub(super) from: Matched,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) count: BTreeMap<String, usize>,
    pub(super) used: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct CreatedEntry {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) entity: String,
    pub(super) at: Time,
    #[cfg_attr(feature = "serde", serde(default))]
    pub(super) values: BTreeMap<String, ValueEntry>,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(Deserialize), serde(untagged))]
pub(super) enum ValueEntry {
    Number(f64),
    Text(String),
}

impl PartialEq for ValueEntry {
    /// Numbers are equal if they differ only by the rounding of a JSON parser.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(one), Self::Text(other)) => one == other,
            (Self::Number(one), Self::Number(other)) => {
                (one - other).abs() <= f64::EPSILON * one.abs().max(other.abs())
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct IncidentEntry {
    pub(super) causes: Vec<CauseEntry>,
    pub(super) tied: usize,
    pub(super) events: Vec<String>,
    pub(super) links: Vec<LinkEntry>,
}

impl IncidentEntry {
    /// Returns the id of the first cause.
    pub(super) fn id(&self) -> &str {
        self.causes.first().map_or("", |cause| cause.id.as_str())
    }

    /// Returns the ids of the rules that created the links.
    pub(super) fn rules(&self) -> Vec<&str> {
        let mut rules: Vec<&str> = self.links.iter().map(|link| link.rule.as_str()).collect();
        rules.sort_unstable();
        rules.dedup();
        rules
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct CauseEntry {
    pub(super) id: String,
    kind: String,
    entity: String,
    pub(super) at: Option<Time>,
    events: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct LinkEntry {
    cause: String,
    effect: String,
    pub(super) rule: String,
    version: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct PendingEntry {
    pub(super) from: Matched,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct ExcludedEntry {
    pub(super) rule: String,
    pub(super) reason: String,
    pub(super) entity: String,
    pub(super) events: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize))]
pub(super) struct RuleEntry {
    pub(super) rule: String,
}

/// A time in the text form of a [`Timestamp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Time(pub(super) Timestamp);

#[cfg(feature = "serde")]
impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let time = text.parse();
        time.map(Self)
            .map_err(|error| serde::de::Error::custom(format!("`{text}`: {error}")))
    }
}

impl From<&Report> for ReportFile {
    fn from(report: &Report) -> Self {
        let entry = |rule: &str| RuleEntry {
            rule: rule.to_owned(),
        };
        let skipped = report.skipped.iter().map(|skipped| entry(&skipped.rule));
        let disabled = report.disabled.iter().map(|disabled| entry(&disabled.rule));
        Self {
            as_of: Time(report.as_of),
            incidents: report.incidents.iter().map(Into::into).collect(),
            created: report.created.iter().map(Into::into).collect(),
            provisional: report.provisional.iter().map(Into::into).collect(),
            pending: report.pending.iter().map(Into::into).collect(),
            excluded: report.excluded.iter().map(Into::into).collect(),
            unexplained: report.unexplained.clone(),
            skipped: skipped.collect(),
            disabled: disabled.collect(),
        }
    }
}

impl From<&Finding> for ResultEntry {
    fn from(finding: &Finding) -> Self {
        Self {
            rule: finding.rule.clone(),
            version: Some(finding.version),
            event: (&finding.event).into(),
            decided_at: Some(Time(finding.decided_at)),
            until: None,
            from: finding.events.clone(),
            count: finding.count.clone(),
            used: Some(finding.is_used),
        }
    }
}

impl From<&Provisional> for ResultEntry {
    fn from(provisional: &Provisional) -> Self {
        Self {
            rule: provisional.rule.clone(),
            version: Some(provisional.version),
            event: (&provisional.event).into(),
            decided_at: None,
            until: Some(Time(provisional.until)),
            from: provisional.events.clone(),
            count: provisional.count.clone(),
            used: None,
        }
    }
}

impl From<&Event> for CreatedEntry {
    fn from(event: &Event) -> Self {
        let values = event.values().iter().map(|(name, value)| {
            let value = match value {
                Value::Number(number) => ValueEntry::Number(number.get()),
                Value::Text(text) => ValueEntry::Text(text.clone()),
            };
            (name.clone(), value)
        });
        Self {
            id: event.id().to_owned(),
            kind: event.kind().to_owned(),
            entity: event.entity().to_owned(),
            at: Time(event.at()),
            values: values.collect(),
        }
    }
}

impl From<&Incident> for IncidentEntry {
    fn from(incident: &Incident) -> Self {
        Self {
            causes: incident.causes.iter().map(Into::into).collect(),
            tied: incident.tied,
            events: incident.events.clone(),
            links: incident.links.iter().map(Into::into).collect(),
        }
    }
}

impl From<&Cause> for CauseEntry {
    fn from(cause: &Cause) -> Self {
        Self {
            id: cause.id.clone(),
            kind: cause.kind.clone(),
            entity: cause.entity.clone(),
            at: cause.at.map(Time),
            events: cause.events.clone(),
        }
    }
}

impl From<&Link> for LinkEntry {
    fn from(link: &Link) -> Self {
        Self {
            cause: link.cause.clone(),
            effect: link.effect.clone(),
            rule: link.rule.clone(),
            version: Some(link.version),
        }
    }
}

impl From<&Pending> for PendingEntry {
    fn from(pending: &Pending) -> Self {
        Self {
            from: pending.events.clone(),
        }
    }
}

impl From<&Excluded> for ExcludedEntry {
    fn from(excluded: &Excluded) -> Self {
        Self {
            rule: excluded.rule.clone(),
            reason: excluded.reason.clone(),
            entity: excluded.entity.clone(),
            events: excluded.events.clone(),
        }
    }
}
