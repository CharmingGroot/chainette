use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use chainette::{
    Cause, Event, Explanation, Finding, IgnoredValue, Impact, Incident, Link, Pending, Report,
    RuleFile, SkipReason, Skipped, Timestamp, Topology, Value,
};
use serde::Serialize;

/// The number of entities that the text output prints for each part of an impact.
const MAX_ENTITIES: usize = 10;

/// The JSON form of a report.
#[derive(Serialize)]
pub struct ReportEntry<'a> {
    as_of: String,
    incidents: Vec<IncidentEntry<'a>>,
    impacts: Vec<ImpactEntry<'a>>,
    created: Vec<FindingEntry<'a>>,
    pending: Vec<PendingEntry<'a>>,
    unexplained: &'a [String],
    ignored: Vec<IgnoredEntry<'a>>,
    skipped: Vec<SkippedEntry<'a>>,
}

#[derive(Serialize)]
struct IncidentEntry<'a> {
    causes: Vec<CauseEntry<'a>>,
    tied: usize,
    events: &'a [String],
    links: Vec<LinkEntry<'a>>,
}

#[derive(Serialize)]
struct CauseEntry<'a> {
    id: &'a str,
    kind: &'a str,
    entity: &'a str,
    at: Option<String>,
    events: &'a [String],
}

#[derive(Serialize)]
struct LinkEntry<'a> {
    cause: &'a str,
    effect: &'a str,
    rule: &'a str,
    version: u32,
}

#[derive(Serialize)]
struct ImpactEntry<'a> {
    entity: &'a str,
    lost: &'a [String],
    dependent: &'a [String],
    rerouted: &'a [String],
}

#[derive(Serialize)]
struct FindingEntry<'a> {
    rule: &'a str,
    version: u32,
    event: CreatedEntry<'a>,
    decided_at: String,
    from: &'a BTreeMap<String, Vec<String>>,
    used: bool,
}

#[derive(Serialize)]
struct CreatedEntry<'a> {
    id: &'a str,
    kind: &'a str,
    entity: &'a str,
    at: String,
    values: BTreeMap<&'a str, ValueEntry<'a>>,
}

#[derive(Serialize)]
struct PendingEntry<'a> {
    rule: &'a str,
    version: u32,
    until: String,
    from: &'a BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
struct IgnoredEntry<'a> {
    field: String,
    value: ValueEntry<'a>,
    events: usize,
}

#[derive(Serialize)]
struct SkippedEntry<'a> {
    rule: &'a str,
    version: u32,
    max_comparisons: Option<u64>,
    skipped_rules: &'a [String],
}

#[derive(Serialize)]
#[serde(untagged)]
enum ValueEntry<'a> {
    Text(&'a str),
    Number(f64),
}

impl<'a> From<&'a Value> for ValueEntry<'a> {
    fn from(value: &'a Value) -> Self {
        match value {
            Value::Text(text) => Self::Text(text),
            Value::Number(number) => Self::Number(number.get()),
        }
    }
}

/// The impacts by entity.
pub type Impacts = BTreeMap<String, Impact>;

/// Returns the impact for the entities of the selected causes. The result is empty if the
/// topology does not define an impact.
pub fn impacts(report: &Report, topology: &Topology) -> Impacts {
    if !topology.defines_impact() {
        return Impacts::new();
    }
    let causes = report.incidents().iter().flat_map(Incident::selected);
    let entities: BTreeSet<&str> = causes.map(Cause::entity).collect();
    let impact = |entity: &str| Some((entity.to_owned(), topology.impact_of(entity)?));
    entities.into_iter().filter_map(impact).collect()
}

impl<'a> ReportEntry<'a> {
    pub fn new(report: &'a Report, impacts: &'a Impacts, as_of: Timestamp) -> Self {
        Self {
            as_of: as_of.to_string(),
            incidents: report.incidents().iter().map(incident_entry).collect(),
            impacts: impacts.iter().map(impact_entry).collect(),
            created: report.created().iter().map(finding_entry).collect(),
            pending: report.pending().iter().map(pending_entry).collect(),
            unexplained: report.unexplained(),
            ignored: report.ignored().iter().map(ignored_entry).collect(),
            skipped: report.skipped().iter().map(skipped_entry).collect(),
        }
    }
}

fn incident_entry(incident: &Incident) -> IncidentEntry<'_> {
    IncidentEntry {
        causes: incident.causes().iter().map(cause_entry).collect(),
        tied: incident.selected().len(),
        events: incident.events(),
        links: incident.links().iter().map(link_entry).collect(),
    }
}

fn cause_entry(cause: &Cause) -> CauseEntry<'_> {
    CauseEntry {
        id: cause.id(),
        kind: cause.kind(),
        entity: cause.entity(),
        at: cause.at().map(|at| at.to_string()),
        events: cause.events(),
    }
}

fn link_entry(link: &Link) -> LinkEntry<'_> {
    LinkEntry {
        cause: link.cause(),
        effect: link.effect(),
        rule: link.rule(),
        version: link.version(),
    }
}

fn impact_entry<'a>((entity, impact): (&'a String, &'a Impact)) -> ImpactEntry<'a> {
    ImpactEntry {
        entity,
        lost: impact.lost(),
        dependent: impact.dependent(),
        rerouted: impact.rerouted(),
    }
}

fn finding_entry(finding: &Finding) -> FindingEntry<'_> {
    let event = finding.event();
    let values = event.values().iter();
    FindingEntry {
        rule: finding.rule(),
        version: finding.version(),
        event: CreatedEntry {
            id: event.id(),
            kind: event.kind(),
            entity: event.entity(),
            at: event.at().to_string(),
            values: values
                .map(|(name, value)| (name.as_str(), value.into()))
                .collect(),
        },
        decided_at: finding.decided_at().to_string(),
        from: finding.events(),
        used: finding.is_used(),
    }
}

fn pending_entry(pending: &Pending) -> PendingEntry<'_> {
    PendingEntry {
        rule: pending.rule(),
        version: pending.version(),
        until: pending.until().to_string(),
        from: pending.events(),
    }
}

fn ignored_entry(ignored: &IgnoredValue) -> IgnoredEntry<'_> {
    IgnoredEntry {
        field: ignored.field().to_string(),
        value: ignored.value().into(),
        events: ignored.events(),
    }
}

fn skipped_entry(skipped: &Skipped) -> SkippedEntry<'_> {
    let (max_comparisons, skipped_rules) = match skipped.reason() {
        SkipReason::MaxComparisons(limit) => (Some(*limit), Default::default()),
        SkipReason::SkippedRules(rules) => (None, rules.as_slice()),
        _ => (None, Default::default()),
    };
    SkippedEntry {
        rule: skipped.rule(),
        version: skipped.version(),
        max_comparisons,
        skipped_rules,
    }
}

/// Returns the report as text. `events` contains the input events.
pub fn report_text(report: &Report, impacts: &Impacts, events: &[Event]) -> String {
    let events: BTreeMap<&str, &Event> = events.iter().map(|event| (event.id(), event)).collect();
    let mut lines = Vec::new();
    for (number, incident) in (1..).zip(report.incidents()) {
        lines.push(format!(
            "incident {number}: {}",
            incident.events().join(", ")
        ));
        let selected = incident.selected().len();
        for (i, cause) in incident.causes().iter().enumerate() {
            let label = match (i < selected, incident.is_tied()) {
                (true, false) => "cause",
                (true, true) => "tied cause",
                (false, _) => "other cause",
            };
            lines.push(format!(
                "  {label}: {}, explains {}",
                cause_text(cause),
                cause.events().join(", ")
            ));
            if let Some(impact) = impacts.get(cause.entity()).filter(|_| i < selected) {
                lines.push(format!("    impact of a failure: {}", impact_text(impact)));
            }
        }
        for link in incident.links() {
            let (cause, effect, rule) = (link.cause(), link.effect(), link.rule());
            lines.push(format!("  link: {cause} -> {effect}, rule {rule}"));
        }
    }
    for finding in report.findings() {
        let event = event_text(finding.event());
        let decided_at = finding.decided_at();
        let decided = if decided_at == finding.event().at() {
            String::new()
        } else {
            format!(", decided at {decided_at}")
        };
        let from = ids_text(finding.events());
        lines.push(format!("finding: {event}{decided}, from {from}"));
    }
    for pending in report.pending() {
        let (rule, until) = (pending.rule(), pending.until());
        let from = ids_text(pending.events());
        lines.push(format!("pending: rule {rule}, until {until}, from {from}"));
    }
    for id in report.unexplained() {
        let event = events.get(id.as_str());
        let event = event.map_or_else(|| id.clone(), |event| event_text(event));
        lines.push(format!("unexplained: {event}"));
    }
    for ignored in report.ignored() {
        let (field, value, events) = (ignored.field(), ignored.value(), ignored.events());
        lines.push(format!("ignored: {field} = {value}, {events} events"));
    }
    for skipped in report.skipped() {
        lines.push(format!("skipped: {skipped}"));
    }
    if lines.is_empty() {
        lines.push("no results".to_owned());
    }
    lines.join("\n") + "\n"
}

fn impact_text(impact: &Impact) -> String {
    let parts = [
        ("lost", impact.lost()),
        ("dependent", impact.dependent()),
        ("rerouted", impact.rerouted()),
    ];
    let parts = parts.iter().filter(|(_, entities)| !entities.is_empty());
    let parts: Vec<String> = parts
        .map(|(name, entities)| {
            let shown = &entities[..entities.len().min(MAX_ENTITIES)];
            let text = format!("{} {name} ({}", entities.len(), shown.join(", "));
            text + if shown.len() < entities.len() {
                ", ...)"
            } else {
                ")"
            }
        })
        .collect();
    if parts.is_empty() {
        return "no other entity".to_owned();
    }
    parts.join(", ")
}

fn ids_text(events: &BTreeMap<String, Vec<String>>) -> String {
    let ids: Vec<&str> = events.values().flatten().map(String::as_str).collect();
    ids.join(", ")
}

fn event_text(event: &Event) -> String {
    let (id, kind, entity, at) = (event.id(), event.kind(), event.entity(), event.at());
    format!("{id} ({kind} at {entity}, {at})")
}

fn cause_text(cause: &Cause) -> String {
    let (id, kind, entity) = (cause.id(), cause.kind(), cause.entity());
    match cause.at() {
        Some(at) => format!("{id} ({kind} at {entity}, {at})"),
        None => format!("{id} ({kind} at {entity}, no event)"),
    }
}

/// Returns the text form of the rule files. `path` is the path of the option
/// `--rules`.
pub fn files_text(path: &str, files: &[RuleFile]) -> String {
    let mut text = String::new();
    for file in files {
        let _ = writeln!(
            text,
            "{}: {}",
            file.path(),
            counted(file.rules().len(), "rule")
        );
        let entries = [
            ("name", file.name()),
            ("description", file.description()),
            ("owner", file.owner()),
        ];
        for (key, value) in entries {
            if let Some(value) = value {
                let words: Vec<&str> = value.split_whitespace().collect();
                let _ = writeln!(text, "  {key}: {}", words.join(" "));
            }
        }
    }
    if files.iter().any(|file| file.path() != path) {
        let rules = files.iter().map(|file| file.rules().len()).sum();
        let _ = writeln!(
            text,
            "{path}: {} in {}",
            counted(rules, "rule"),
            counted(files.len(), "file")
        );
    }
    text
}

/// Returns a number with a noun, such as `1 rule` or `3 rules`.
fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

/// `can_be_silent` adds a note about a cause without an event.
pub fn explanation_text(explanation: &Explanation, can_be_silent: bool) -> String {
    let result = if explanation.is_match() {
        "matches"
    } else {
        "does not match"
    };
    let mut text = format!("rule {} {result}\n", explanation.rule());
    for condition in explanation.conditions() {
        let state = condition.state();
        let _ = write!(text, "  {state:<14} {}", condition.requirement());
        if let Some(found) = condition.found() {
            let _ = write!(text, ": {found}");
        }
        text.push('\n');
    }
    if can_be_silent {
        text += "  note: `--silent <entity>` evaluates a cause without an event\n";
    }
    text
}
