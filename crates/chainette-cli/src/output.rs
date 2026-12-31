use std::collections::BTreeMap;
use std::fmt::Write;

use chainette::{
    Cause, ChangedPart, Diff, Disabled, Event, Explanation, Impact, Preference, Report, RuleFile,
    Setting,
};
use chainette_cli::files::printable;
use serde::Serialize;

/// The number of entities that the report prints for each part of an impact.
const MAX_ENTITIES: usize = 10;

/// Returns the report as text. `events` contains the input events.
pub fn report_text(report: &Report, events: &[Event]) -> String {
    let events: BTreeMap<&str, &Event> = events.iter().map(|event| (event.id(), event)).collect();
    let mut lines = Vec::new();
    for skipped in report.skipped() {
        lines.push(format!("skipped: {skipped}"));
    }
    for warning in report.warnings() {
        lines.push(format!("warning: {warning}"));
    }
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
            let weight = cause.weight();
            let weight =
                weight.map_or(String::new(), |weight| format!(", weight {}", weight.get()));
            lines.push(format!(
                "  {label}: {}{weight}, explains {}",
                cause_text(cause),
                cause.events().join(", ")
            ));
            if let Some(impact) = report
                .impacts()
                .get(cause.entity())
                .filter(|_| i < selected)
            {
                lines.push(format!(
                    "    impact of a failure: {}",
                    impact_text(impact, MAX_ENTITIES)
                ));
            }
        }
        if let Some(preference) = incident.prefer_largest() {
            lines.push(format!("  selected by the {}", preference_text(preference)));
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
        let from = ids_text(finding.events(), finding.count());
        lines.push(format!("finding: {event}{decided}, from {from}"));
    }
    for provisional in report.provisional() {
        let (event, until) = (event_text(provisional.event()), provisional.until());
        let from = ids_text(provisional.events(), provisional.count());
        lines.push(format!("provisional: {event}, until {until}, from {from}"));
    }
    for pending in report.pending() {
        let (rule, until) = (pending.rule(), pending.until());
        let from = ids_text(pending.events(), pending.count());
        lines.push(format!("pending: rule {rule}, until {until}, from {from}"));
    }
    for excluded in report.excluded() {
        let (rule, entity) = (excluded.rule(), excluded.entity());
        let at = excluded.at();
        let at = at.map_or_else(|| "no event".to_owned(), |at| at.to_string());
        let (from, reason) = (excluded.events().join(", "), excluded.reason());
        let from = from + &total_text(excluded.count(), None);
        lines.push(format!(
            "excluded: rule {rule} at {entity}, {at}, from {from}, reason: {reason}"
        ));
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
    if lines.is_empty() {
        lines.push("no results".to_owned());
    }
    lines.extend(report.disabled().iter().map(disabled_text));
    for (name, value) in report.settings() {
        lines.push(format!("setting: {name} = {value}"));
    }
    let lines: Vec<String> = lines.iter().map(|line| printable(line)).collect();
    lines.join("\n") + "\n"
}

/// Returns the differences as text. The unchanged results are only counted.
pub fn diff_text(diff: &Diff) -> String {
    let mut lines = Vec::new();
    for (name, differences) in [("results", diff.results()), ("incidents", diff.incidents())] {
        lines.push(format!(
            "{name}: {} added, {} changed, {} unchanged, {} removed",
            differences.added().len(),
            differences.changed().len(),
            differences.unchanged().len(),
            differences.removed().len()
        ));
        for id in differences.added() {
            lines.push(format!("  added: {id}"));
        }
        for changed in differences.changed() {
            let (previous, current) = (changed.previous(), changed.current());
            let id = if previous == current {
                current.to_owned()
            } else {
                format!("{previous} -> {current}")
            };
            let parts: Vec<String> = changed.parts().iter().map(ChangedPart::to_string).collect();
            lines.push(format!("  changed: {id}, parts: {}", parts.join(", ")));
        }
        for removed in differences.removed() {
            lines.push(format!("  removed: {}, {}", removed.id(), removed.reason()));
        }
    }
    let lines: Vec<String> = lines.iter().map(|line| printable(line)).collect();
    lines.join("\n") + "\n"
}

/// The impacts in the form of the list `impacts` of a report.
#[derive(Serialize)]
pub struct Impacts<'a> {
    impacts: Vec<ImpactOf<'a>>,
}

#[derive(Serialize)]
struct ImpactOf<'a> {
    entity: &'a str,
    lost: &'a [String],
    dependent: &'a [String],
    rerouted: &'a [String],
}

impl<'a> Impacts<'a> {
    pub fn new(impacts: &'a [(&str, Impact)]) -> Self {
        let impacts = impacts.iter().map(|(entity, impact)| ImpactOf {
            entity,
            lost: impact.lost(),
            dependent: impact.dependent(),
            rerouted: impact.rerouted(),
        });
        Self {
            impacts: impacts.collect(),
        }
    }
}

/// Returns one line with all affected entities for each failed entity.
pub fn impacts_text(impacts: &[(&str, Impact)]) -> String {
    let lines = impacts.iter().map(|(entity, impact)| {
        let text = format!("{entity}: {}", impact_text(impact, usize::MAX));
        printable(&text) + "\n"
    });
    lines.collect()
}

/// Lists at most `limit` entities for each part of the impact.
fn impact_text(impact: &Impact, limit: usize) -> String {
    let parts = [
        ("lost", impact.lost()),
        ("dependent", impact.dependent()),
        ("rerouted", impact.rerouted()),
    ];
    let parts = parts.iter().filter(|(_, entities)| !entities.is_empty());
    let parts: Vec<String> = parts
        .map(|(name, entities)| {
            let shown = &entities[..entities.len().min(limit)];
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

/// Returns the line for a rule that was not evaluated because it is disabled.
pub fn disabled_text(disabled: &Disabled) -> String {
    format!("disabled: rule `{}`", disabled.rule())
}

fn ids_text(events: &BTreeMap<String, Vec<String>>, count: &BTreeMap<String, usize>) -> String {
    let ids: Vec<&str> = events.values().flatten().map(String::as_str).collect();
    ids.join(", ") + &total_text(count, Some(events))
}

/// Returns the number of all events of each entry with `max_listed_events`. Entries of which
/// `listed` contains all events are omitted.
pub fn total_text(
    count: &BTreeMap<String, usize>,
    listed: Option<&BTreeMap<String, Vec<String>>>,
) -> String {
    let listed = |name: &String| listed.and_then(|listed| listed.get(name)).map(Vec::len);
    let limited = count
        .iter()
        .filter(|&(name, &all)| listed(name) != Some(all));
    let entries: Vec<String> = limited
        .map(|(name, all)| format!("{name}: {all} events in total"))
        .collect();
    if entries.is_empty() {
        return String::new();
    }
    format!(" ({})", entries.join(", "))
}

fn event_text(event: &Event) -> String {
    let (id, kind, entity, at) = (event.id(), event.kind(), event.entity(), event.at());
    format!("{id} ({kind} at {entity}, {at})")
}

/// Returns the compared value and the number of each cause, in descending order.
fn preference_text(preference: &Preference) -> String {
    let mut causes: Vec<_> = preference.causes().iter().collect();
    causes.sort_by(|(a, one), (b, other)| (other, a).cmp(&(one, b)));
    let causes = causes.into_iter();
    let causes: Vec<String> = causes
        .map(|(id, number)| format!("{} ({id})", number.get()))
        .collect();
    format!("largest {}: {}", preference.value(), causes.join(", "))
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
pub fn files_text(path: &str, files: &[RuleFile], settings: &BTreeMap<String, Setting>) -> String {
    let mut text = String::new();
    for file in files {
        let _ = writeln!(
            text,
            "{}: {}{}",
            file.path(),
            counted(file.rules().len(), "rule"),
            exceptions_text(file.exceptions())
        );
        let entries = [
            ("name", file.name()),
            ("description", file.description()),
            ("owner", file.owner()),
        ];
        for (key, value) in entries {
            if let Some(value) = value {
                let words: Vec<&str> = value.split_whitespace().collect();
                let _ = writeln!(text, "  {key}: {}", printable(&words.join(" ")));
            }
        }
        for rule in file.disabled() {
            let _ = writeln!(text, "  disabled: {}", printable(rule));
        }
        for (name, default) in file.settings() {
            let value = settings.get(name).unwrap_or(default);
            let default = if value == default {
                String::new()
            } else {
                format!(", {default} by default")
            };
            let _ = writeln!(text, "  setting: {name} = {value}{default}");
        }
    }
    if files.iter().any(|file| file.path() != path) {
        let rules = files.iter().map(|file| file.rules().len()).sum();
        let exceptions = files.iter().map(RuleFile::exceptions).sum();
        let _ = writeln!(
            text,
            "{path}: {}{} in {}",
            counted(rules, "rule"),
            exceptions_text(exceptions),
            counted(files.len(), "file")
        );
    }
    text
}

fn exceptions_text(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    format!(", {}", counted(count, "exception"))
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
    let mut text = format!("rule {} {result}\n", printable(explanation.rule()));
    for condition in explanation.conditions() {
        let state = condition.state();
        let _ = write!(text, "  {state:<14} {}", printable(condition.requirement()));
        if let Some(found) = condition.found() {
            let _ = write!(text, ": {}", printable(found));
        }
        text.push('\n');
    }
    if let Some(until) = explanation.until() {
        let _ = writeln!(
            text,
            "  note: a later event can change this result until {until}"
        );
    }
    if can_be_silent {
        text += "  note: `--silent <entity>` evaluates a cause without an event\n";
    }
    text
}
