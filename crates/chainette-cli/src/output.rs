use std::collections::BTreeMap;
use std::fmt::Write;

use chainette::{Cause, Event, Explanation, Impact, Report, RuleFile};

/// The number of entities that the text output prints for each part of an impact.
const MAX_ENTITIES: usize = 10;

/// Returns the report as text. `events` contains the input events.
pub fn report_text(report: &Report, events: &[Event]) -> String {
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
            if let Some(impact) = report
                .impacts()
                .get(cause.entity())
                .filter(|_| i < selected)
            {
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
    for provisional in report.provisional() {
        let (event, until) = (event_text(provisional.event()), provisional.until());
        let from = ids_text(provisional.events());
        lines.push(format!("provisional: {event}, until {until}, from {from}"));
    }
    for pending in report.pending() {
        let (rule, until) = (pending.rule(), pending.until());
        let from = ids_text(pending.events());
        lines.push(format!("pending: rule {rule}, until {until}, from {from}"));
    }
    for excluded in report.excluded() {
        let (rule, entity) = (excluded.rule(), excluded.entity());
        let at = excluded.at();
        let at = at.map_or_else(|| "no event".to_owned(), |at| at.to_string());
        let (from, reason) = (excluded.events().join(", "), excluded.reason());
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
    for skipped in report.skipped() {
        lines.push(format!("skipped: {skipped}"));
    }
    for warning in report.warnings() {
        lines.push(format!("warning: {warning}"));
    }
    if lines.is_empty() {
        lines.push("no results".to_owned());
    }
    let lines: Vec<String> = lines.iter().map(|line| printable(line)).collect();
    lines.join("\n") + "\n"
}

/// Replaces characters that change the display of the other text, such as line breaks and
/// terminal commands, by their escaped form.
pub fn printable(text: &str) -> String {
    let changes_display = |c: char| {
        let is_separator = matches!(c, '\u{2028}' | '\u{2029}');
        let is_direction = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        c.is_control() || is_separator || is_direction
    };
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        if changes_display(c) {
            result.extend(c.escape_default());
        } else {
            result.push(c);
        }
    }
    result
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
