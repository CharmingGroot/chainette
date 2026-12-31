//! The report as one HTML file without scripts or references to other files.

mod graph;
mod timeline;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write;

use chainette::{Cause, Event, Finding, Impact, Incident, Report, Timestamp, Topology};

use crate::output::total_text;

const STYLE: &str = include_str!("report.css");

/// The number of incidents with drawings. Further incidents are listed in a table.
const MAX_INCIDENTS: usize = 50;

/// The number of explained events up to which their table is open.
const OPEN_ROWS: usize = 12;

/// The number of rows in each table.
const MAX_ROWS: usize = 500;

pub struct Input<'a> {
    pub report: &'a Report,
    pub topology: &'a Topology,
    pub events: &'a [Event],
    /// The number of lines of the event file that were excluded.
    pub excluded: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Input,
    Created,
    Silent,
}

/// An event or a cause without an event.
#[derive(Debug, Clone, Copy)]
struct Item<'a> {
    id: &'a str,
    kind: &'a str,
    entity: &'a str,
    at: Option<Timestamp>,
    source: Source,
}

type Items<'a> = BTreeMap<&'a str, Item<'a>>;

/// The connection of an incident between a cause and an event.
struct Wire<'a> {
    cause: Item<'a>,
    effect: Item<'a>,
    rule: &'a str,
}

/// Returns the complete page.
pub fn page(input: &Input<'_>) -> String {
    let Input { report, events, .. } = input;
    let mut items: Items<'_> = BTreeMap::new();
    for event in *events {
        items.insert(event.id(), item(event, Source::Input));
    }
    for finding in report.created() {
        items.insert(finding.event().id(), item(finding.event(), Source::Created));
    }
    let mut body = head(input);
    body += "<main class=\"wrap\">\n";
    overview(&mut body, report.incidents(), &items);
    for (number, incident) in (1..).zip(report.incidents().iter().take(MAX_INCIDENTS)) {
        incident_section(&mut body, number, incident, input, &items);
    }
    further_incidents(&mut body, report.incidents());
    findings(&mut body, report);
    provisional(&mut body, report);
    pending(&mut body, report);
    excluded(&mut body, report);
    unexplained(&mut body, report, &items);
    ignored(&mut body, report);
    warnings(&mut body, report);
    disabled(&mut body, report);
    settings(&mut body, report);
    body += "</main>\n";
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
         <title>Correlation report</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

fn item(event: &Event, source: Source) -> Item<'_> {
    Item {
        id: event.id(),
        kind: event.kind(),
        entity: event.entity(),
        at: Some(event.at()),
        source,
    }
}

fn head(input: &Input<'_>) -> String {
    let Input { report, events, .. } = input;
    let incidents = report.incidents().len();
    let explained: BTreeSet<&String> = report
        .incidents()
        .iter()
        .flat_map(Incident::events)
        .collect();
    let explained = explained.len();
    let title = if incidents == 0 {
        format!("No incidents in {}", count(events.len(), "event"))
    } else {
        let verb = if incidents == 1 {
            "explains"
        } else {
            "explain"
        };
        let incidents = count(incidents, "incident");
        format!(
            "{incidents} {verb} {explained} of {}",
            count(events.len(), "event")
        )
    };
    let mut text = String::from("<header><div class=\"wrap\">\n<div class=\"name\">");
    text += "<svg width=\"34\" height=\"18\" viewBox=\"0 0 34 18\" aria-hidden=\"true\" fill=\"none\" stroke-width=\"3\">\
             <rect x=\"2\" y=\"4\" width=\"13\" height=\"9\" rx=\"4.5\" stroke=\"var(--copper)\"/>\
             <rect x=\"19\" y=\"4\" width=\"13\" height=\"9\" rx=\"4.5\" stroke=\"var(--steel)\"/>\
             <path d=\"M11 8.5h12\" stroke=\"var(--soft)\"/></svg>";
    let _ = write!(
        text,
        "Correlation report, events up to {} UTC</div>\n<h1>{title}</h1>\n",
        date_and_time(input.report.as_of())
    );
    if input.excluded > 0 {
        let lines = count(input.excluded, "invalid line");
        let _ = writeln!(
            text,
            "<div class=\"notice\"><strong>The input is incomplete.</strong>\
             <p>Excluded: {lines} of the event file</p></div>"
        );
    }
    if !report.skipped().is_empty() {
        text += "<div class=\"notice\"><strong>The result is incomplete.</strong>";
        for skipped in report.skipped() {
            let _ = write!(text, "<p>Skipped: {}</p>", escaped(&skipped.to_string()));
        }
        text += "</div>\n";
    }
    let counts = [
        ("incident-1", "incident", incidents),
        ("findings", "finding", report.findings().count()),
        (
            "provisional",
            "provisional result",
            report.provisional().len(),
        ),
        ("pending", "pending rule", report.pending().len()),
        ("excluded", "excluded result", report.excluded().len()),
        (
            "unexplained",
            "unexplained event",
            report.unexplained().len(),
        ),
        ("warnings", "warning", report.warnings().len()),
    ];
    let links = counts.iter().filter(|(.., number)| *number > 0);
    let links: String = links
        .map(|(id, name, number)| format!("<a href=\"#{id}\">{}</a>", count(*number, name)))
        .collect();
    if !links.is_empty() {
        let _ = writeln!(text, "<nav>{links}</nav>");
    }
    text + "</div></header>\n"
}

/// Shows the time of all incidents, if there are several.
fn overview(body: &mut String, incidents: &[Incident], items: &Items<'_>) {
    if incidents.len() < 2 {
        return;
    }
    let shown = &incidents[..incidents.len().min(MAX_INCIDENTS)];
    let times = |incident: &Incident| {
        let causes = incident.selected().iter().filter_map(Cause::at);
        let events = incident.events().iter();
        let events = events.filter_map(|id| items.get(id.as_str())?.at);
        let times: BTreeSet<Timestamp> = causes.chain(events).collect();
        Some((*times.first()?, *times.last()?))
    };
    let spans: Vec<Option<(Timestamp, Timestamp)>> = shown.iter().map(times).collect();
    let axis = timeline::Axis::new(spans.iter().flatten().flat_map(|&(from, to)| [from, to]));
    let has_weight = incidents.iter().any(|incident| incident.weight().is_some());
    let order = if has_weight { "weight" } else { "time" };
    let _ = write!(
        body,
        "<section class=\"overview\"><h2>Incidents in the order of {order}</h2>\n<div class=\"lanes\">"
    );
    axis.write(body);
    for ((number, incident), span) in (1..).zip(shown).zip(spans) {
        let (Some(cause), Some((from, to))) = (incident.causes().first(), span) else {
            continue;
        };
        let (from, to) = (axis.position(from), axis.position(to));
        let (mut text, position) = (cause_name(cause), timeline::beside(from));
        if incident.is_tied() {
            let _ = write!(
                text,
                " or {}",
                count(incident.selected().len() - 1, "other cause")
            );
        }
        let _ = write!(
            body,
            "<a href=\"#incident-{number}\"><div class=\"lane\"><div>Incident {number}</div><div class=\"track\">\
             <span class=\"label\" style=\"{position}\">{text}, {}</span>\
             <span class=\"bar\" style=\"left:calc({from:.2}% - 5px);width:calc({:.2}% + 11px)\"></span></div></div></a>",
            count(incident.events().len(), "event"),
            to - from,
        );
    }
    body.push_str("</div></section>\n");
}

fn incident_section<'a>(
    body: &mut String,
    number: usize,
    incident: &'a Incident,
    input: &Input<'a>,
    items: &Items<'a>,
) {
    let selected = incident.selected();
    let Some(cause) = selected.first() else {
        return;
    };
    let mut items = items.clone();
    for cause in incident.causes().iter().filter(|cause| cause.is_silent()) {
        items.insert(
            cause.id(),
            Item {
                id: cause.id(),
                kind: cause.kind(),
                entity: cause.entity(),
                at: None,
                source: Source::Silent,
            },
        );
    }
    let causes: Vec<Item<'_>> = selected
        .iter()
        .filter_map(|cause| items.get(cause.id()).copied())
        .collect();
    let wires = wires(incident, &causes, &items);

    let _ = write!(
        body,
        "<section id=\"incident-{number}\"><p class=\"soft\">Incident {number}</p>"
    );
    if incident.is_tied() {
        let names: Vec<String> = selected.iter().map(cause_name).collect();
        let _ = write!(
            body,
            "<h2>{} equally likely causes</h2><p>{}</p>",
            selected.len(),
            names.join("<br>")
        );
    } else {
        let (kind, entity) = (escaped(cause.kind()), escaped(cause.entity()));
        let _ = write!(
            body,
            "<h2>{kind} <span class=\"at\">at</span> {entity}</h2>"
        );
    }
    let entities: BTreeSet<&str> = wires.iter().map(|wire| wire.effect.entity).collect();
    let _ = write!(
        body,
        "<p class=\"soft\">{} on {}.",
        count(incident.events().len(), "explained event"),
        entities_text(entities.len()),
    );
    if selected.iter().any(Cause::is_silent) {
        body.push_str(if incident.is_tied() {
            " At least one of the causes has no event."
        } else {
            " The cause has no event."
        });
    }
    if let Some(weight) = incident.weight() {
        let _ = write!(body, " The weight of the incident is {}.", weight.get());
    }
    if let Some(preference) = incident.prefer_largest() {
        let numbers: BTreeSet<_> = preference.causes().values().collect();
        let mut numbers = numbers.into_iter().rev();
        if let (Some(largest), Some(next)) = (numbers.next(), numbers.next()) {
            let _ = write!(
                body,
                " Of {} equal causes, {} the largest {}: {}, followed by {}.",
                preference.causes().len(),
                if incident.is_tied() {
                    "they have"
                } else {
                    "it has"
                },
                escaped(preference.value()),
                largest.get(),
                next.get(),
            );
        }
    }
    body.push_str("</p>\n");

    timeline::write(body, &causes, &wires);
    let impacts: Vec<&Impact> = selected
        .iter()
        .filter_map(|cause| input.report.impacts().get(cause.entity()))
        .collect();
    graph::write(body, input.topology, &causes, &wires, &impacts);
    effects(body, &wires);
    other_causes(body, incident);
    body.push_str("</section>\n");
}

/// Returns the links that start at the selected causes, directly or over other events.
fn wires<'a>(incident: &'a Incident, causes: &[Item<'a>], items: &Items<'a>) -> Vec<Wire<'a>> {
    let mut of_cause: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for link in incident.links() {
        of_cause.entry(link.cause()).or_default().push(link);
    }
    let mut waiting: VecDeque<&str> = causes.iter().map(|cause| cause.id).collect();
    let mut seen: BTreeSet<&str> = waiting.iter().copied().collect();
    let mut wires = Vec::new();
    while let Some(id) = waiting.pop_front() {
        for link in of_cause.get(id).into_iter().flatten() {
            let (Some(&cause), Some(&effect)) = (items.get(id), items.get(link.effect())) else {
                continue;
            };
            let rule = link.rule();
            wires.push(Wire {
                cause,
                effect,
                rule,
            });
            if seen.insert(link.effect()) {
                waiting.push_back(link.effect());
            }
        }
    }
    wires
}

fn effects(body: &mut String, wires: &[Wire<'_>]) {
    let mut rows = BTreeMap::new();
    for wire in wires {
        let key = (wire.effect.at, wire.effect.id);
        let (_, reasons) = rows.entry(key).or_insert_with(|| (wire.effect, Vec::new()));
        let (cause, rule) = (item_name(&wire.cause), escaped(wire.rule));
        reasons.push(format!(
            "{cause} <span class=\"soft\">by rule {rule}</span>"
        ));
    }
    let number = rows.len();
    let rows = rows.values().map(|(effect, reasons)| {
        let (kind, entity) = (escaped(effect.kind), escaped(effect.entity));
        let id = escaped(effect.id);
        [
            time_cell(effect.at),
            format!("{kind} <span class=\"soft\">{id}</span>"),
            entity,
            reasons.join("<br>"),
        ]
    });
    let open = if number <= OPEN_ROWS { " open" } else { "" };
    let _ = writeln!(
        body,
        "<details{open}><summary>{}</summary>",
        count(number, "explained event")
    );
    table(body, ["Time", "Event", "Entity", "Caused by"], rows);
    body.push_str("</details>\n");
}

fn other_causes(body: &mut String, incident: &Incident) {
    let others = &incident.causes()[incident.selected().len()..];
    if others.is_empty() {
        return;
    }
    let all = incident.events().len();
    let _ = writeln!(
        body,
        "<details><summary>{}</summary>",
        count(others.len(), "less likely cause")
    );
    let rows = others.iter().map(|cause| {
        let time = match cause.at() {
            Some(at) => time_cell(Some(at)),
            None => "no event".to_owned(),
        };
        let weight = cause.weight();
        let weight = weight.map_or(String::new(), |weight| format!(", weight {}", weight.get()));
        let explained = format!("{} of {all}{weight}", cause.events().len());
        [cause_name(cause), time, explained]
    });
    table(body, ["Cause", "Time", "Explained events"], rows);
    body.push_str("</details>\n");
}

fn further_incidents(body: &mut String, incidents: &[Incident]) {
    let further = incidents.get(MAX_INCIDENTS..).unwrap_or_default();
    if further.is_empty() {
        return;
    }
    let _ = writeln!(
        body,
        "<section><h2>{}</h2>",
        count(further.len(), "further incident")
    );
    let rows = further.iter().map(|incident| {
        let causes: Vec<String> = incident.selected().iter().map(cause_name).collect();
        let time = time_cell(incident.selected().iter().find_map(Cause::at));
        [
            time,
            causes.join("<br>"),
            incident.events().len().to_string(),
        ]
    });
    table(body, ["Time", "Cause", "Events"], rows);
    body.push_str("</section>\n");
}

fn findings(body: &mut String, report: &Report) {
    let mut findings: Vec<&Finding> = report.findings().collect();
    if findings.is_empty() {
        return;
    }
    findings.sort_by_key(|finding| finding.event().at());
    body.push_str("<section id=\"findings\"><h2>Findings</h2>\n");
    let rows = findings.into_iter().map(|finding| {
        let event = finding.event();
        let mut time = date_and_time(event.at());
        if finding.decided_at() != event.at() {
            let decided = date_and_time(finding.decided_at());
            time.push_str(&format!(
                "<br><span class=\"soft\">decided at {decided}</span>"
            ));
        }
        [
            time,
            created_cell(event),
            escaped(finding.rule()),
            matched(finding.events(), finding.count()),
        ]
    });
    table(body, ["Time", "Finding", "Rule", "From the events"], rows);
    body.push_str("</section>\n");
}

/// Returns the kind, the entity and the values of a created event.
fn created_cell(event: &Event) -> String {
    let values = event.values().iter();
    let values: Vec<String> = values
        .map(|(name, value)| format!("{} {}", escaped(name), escaped(&value.to_string())))
        .collect();
    let name = format!(
        "{} <span class=\"at\">at</span> {}",
        escaped(event.kind()),
        escaped(event.entity())
    );
    if values.is_empty() {
        return name;
    }
    format!(
        "{name}<br><span class=\"soft\">{}</span>",
        values.join(", ")
    )
}

fn provisional(body: &mut String, report: &Report) {
    if report.provisional().is_empty() {
        return;
    }
    body.push_str(
        "<section id=\"provisional\"><h2>Provisional results that later events can change</h2>\n",
    );
    let rows = report.provisional().iter().map(|provisional| {
        [
            time_cell(Some(provisional.event().at())),
            created_cell(provisional.event()),
            escaped(provisional.rule()),
            time_cell(Some(provisional.until())),
            matched(provisional.events(), provisional.count()),
        ]
    });
    let titles = ["Time", "Result", "Rule", "Decided at", "From the events"];
    table(body, titles, rows);
    body.push_str("</section>\n");
}

fn pending(body: &mut String, report: &Report) {
    if report.pending().is_empty() {
        return;
    }
    body.push_str("<section id=\"pending\"><h2>Rules that wait for later events</h2>\n");
    let rows = report.pending().iter().map(|pending| {
        [
            time_cell(Some(pending.until())),
            escaped(pending.rule()),
            matched(pending.events(), pending.count()),
        ]
    });
    table(body, ["Decided at", "Rule", "From the events"], rows);
    body.push_str("</section>\n");
}

fn excluded(body: &mut String, report: &Report) {
    if report.excluded().is_empty() {
        return;
    }
    body.push_str("<section id=\"excluded\"><h2>Results excluded by an exception</h2>\n");
    let rows = report.excluded().iter().map(|excluded| {
        [
            time_cell(excluded.at()),
            escaped(excluded.rule()),
            escaped(excluded.entity()),
            escaped(excluded.reason()),
            ids(excluded.events()) + &escaped(&total_text(excluded.count(), None)),
        ]
    });
    table(body, ["Time", "Rule", "Entity", "Reason", "Events"], rows);
    body.push_str("</section>\n");
}

fn unexplained(body: &mut String, report: &Report, items: &Items<'_>) {
    if report.unexplained().is_empty() {
        return;
    }
    body.push_str("<section id=\"unexplained\"><h2>Events without an explanation</h2>\n");
    let rows = report.unexplained().iter().map(|id| {
        let item = items.get(id.as_str());
        let kind = item.map(|item| escaped(item.kind)).unwrap_or_default();
        let entity = item.map(|item| escaped(item.entity)).unwrap_or_default();
        let kind = format!("{kind} <span class=\"soft\">{}</span>", escaped(id));
        [time_cell(item.and_then(|item| item.at)), kind, entity]
    });
    table(body, ["Time", "Event", "Entity"], rows);
    body.push_str("</section>\n");
}

fn warnings(body: &mut String, report: &Report) {
    if report.warnings().is_empty() {
        return;
    }
    body.push_str("<section id=\"warnings\"><h2>Possible errors in the rules or the input</h2>\n");
    let rows = report.warnings().iter();
    let rows = rows.map(|warning| [escaped(&warning.to_string())]);
    table(body, ["Warning"], rows);
    body.push_str("</section>\n");
}

fn disabled(body: &mut String, report: &Report) {
    if report.disabled().is_empty() {
        return;
    }
    body.push_str("<section><h2>Disabled rules</h2>\n");
    let rows = report.disabled().iter();
    let rows = rows.map(|disabled| [escaped(disabled.rule()), disabled.version().to_string()]);
    table(body, ["Rule", "Version"], rows);
    body.push_str("</section>\n");
}

fn settings(body: &mut String, report: &Report) {
    if report.settings().is_empty() {
        return;
    }
    body.push_str("<section><h2>Settings</h2>\n");
    let rows = report.settings().iter();
    let rows = rows.map(|(name, value)| [escaped(name), escaped(&value.to_string())]);
    table(body, ["Setting", "Value"], rows);
    body.push_str("</section>\n");
}

fn ignored(body: &mut String, report: &Report) {
    if report.ignored().is_empty() {
        return;
    }
    body.push_str("<section><h2>Values that do not relate events</h2>\n");
    let rows = report.ignored().iter().map(|ignored| {
        [
            escaped(&ignored.field().to_string()),
            escaped(&ignored.value().to_string()),
            ignored.events().to_string(),
        ]
    });
    table(body, ["Field", "Value", "Events"], rows);
    body.push_str("</section>\n");
}

/// Writes a table. The cells contain HTML.
fn table<const N: usize>(
    body: &mut String,
    head: [&str; N],
    mut rows: impl Iterator<Item = [String; N]>,
) {
    body.push_str("<div class=\"scroll\"><table><thead><tr>");
    for name in head {
        let _ = write!(body, "<th>{name}</th>");
    }
    body.push_str("</tr></thead><tbody>\n");
    for row in rows.by_ref().take(MAX_ROWS) {
        body.push_str("<tr>");
        for cell in row {
            let _ = write!(body, "<td>{cell}</td>");
        }
        body.push_str("</tr>\n");
    }
    body.push_str("</tbody></table></div>\n");
    let omitted = rows.count();
    if omitted > 0 {
        let _ = writeln!(
            body,
            "<p class=\"soft\">{} not shown.</p>",
            count(omitted, "further row")
        );
    }
}

/// Returns the ids of the listed events, and the number of all events if some are not listed.
fn matched(events: &BTreeMap<String, Vec<String>>, count: &BTreeMap<String, usize>) -> String {
    ids(events.values().flatten()) + &escaped(&total_text(count, Some(events)))
}

fn ids<'a>(events: impl IntoIterator<Item = &'a String>) -> String {
    let ids: Vec<&String> = events.into_iter().collect();
    let shown = ids
        .iter()
        .take(12)
        .map(|id| escaped(id))
        .collect::<Vec<_>>();
    let text = shown.join(", ");
    match ids.len() - shown.len() {
        0 => text,
        omitted => format!("{text} and {omitted} more"),
    }
}

fn cause_name(cause: &Cause) -> String {
    format!("{} at {}", escaped(cause.kind()), escaped(cause.entity()))
}

fn item_name(item: &Item<'_>) -> String {
    format!("{} at {}", escaped(item.kind), escaped(item.entity))
}

fn entities_text(number: usize) -> String {
    match number {
        1 => "1 entity".to_owned(),
        _ => format!("{number} entities"),
    }
}

fn count(number: usize, name: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {name}{plural}")
}

fn time_cell(at: Option<Timestamp>) -> String {
    at.map(date_and_time).unwrap_or_default()
}

/// Returns the date and the time of day in UTC, such as `2026-01-05 14:00:00`.
fn date_and_time(at: Timestamp) -> String {
    at.to_string().replace('T', " ").replace('Z', "")
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped += "&amp;",
            '<' => escaped += "&lt;",
            '>' => escaped += "&gt;",
            '"' => escaped += "&quot;",
            '\'' => escaped += "&#39;",
            _ => escaped.push(character),
        }
    }
    escaped
}
