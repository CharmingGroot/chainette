//! Reads events and expected results from the files of an example.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chainette::{Correlator, Event, Number, Report, RuleSet, Timestamp, Topology, Value};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventEntry {
    id: String,
    at: String,
    kind: String,
    entity: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    values: BTreeMap<String, ValueEntry>,
    source: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ValueEntry {
    Number(f64),
    Text(String),
}

impl ValueEntry {
    fn value(self) -> Value {
        match self {
            Self::Number(number) => Number::new(number).expect("a finite number").into(),
            Self::Text(text) => text.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub as_of: String,
    pub created: Vec<ExpectedFinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedFinding {
    rule: String,
    event: ExpectedEvent,
    from: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    used: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedEvent {
    kind: String,
    entity: String,
    at: String,
    #[serde(default)]
    values: BTreeMap<String, ValueEntry>,
}

/// One line for each created event, so that a difference is easy to read.
pub fn expected_lines(expected: Expected) -> Vec<String> {
    let line = |finding: ExpectedFinding| {
        let event = finding.event;
        let values: BTreeMap<_, _> = event
            .values
            .into_iter()
            .map(|(name, value)| (name, value.value()))
            .collect();
        describe(
            &finding.rule,
            (&event.kind, &event.entity, time(&event.at), &values),
            &finding.from,
            finding.used,
        )
    };
    expected.created.into_iter().map(line).collect()
}

pub fn lines(report: &Report) -> Vec<String> {
    let line = |finding: &chainette::Finding| {
        let event = finding.event();
        describe(
            finding.rule(),
            (event.kind(), event.entity(), event.at(), event.values()),
            finding.events(),
            finding.is_used(),
        )
    };
    report.created().iter().map(line).collect()
}

fn describe(
    rule: &str,
    (kind, entity, at, values): (&str, &str, Timestamp, &BTreeMap<String, Value>),
    from: &BTreeMap<String, Vec<String>>,
    is_used: bool,
) -> String {
    let at = at.as_millis();
    format!("{rule}: {kind} at {entity}, {at} ms, {values:?}, from {from:?}, used: {is_used}")
}

pub struct Example {
    pub correlator: Correlator,
    pub events: Vec<Event>,
    pub expected: Expected,
}

pub fn example(directory: &Path) -> Example {
    let text = |name: &str| fs::read_to_string(directory.join(name));
    let rules = RuleSet::from_yaml(&text("rules.yaml").expect("rules.yaml"))
        .unwrap_or_else(|errors| panic!("{}: {errors}", directory.display()));
    let topology = text("topology.yaml").map_or_else(
        |_| Topology::default(),
        |text| {
            Topology::from_yaml(&text)
                .unwrap_or_else(|errors| panic!("{}: {errors}", directory.display()))
        },
    );
    Example {
        correlator: Correlator::new(rules, topology)
            .unwrap_or_else(|errors| panic!("{}: {errors}", directory.display())),
        events: events(&text("events.jsonl").expect("events.jsonl")),
        expected: serde_saphyr::from_str(&text("expected.yaml").expect("expected.yaml"))
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display())),
    }
}

pub fn events(lines: &str) -> Vec<Event> {
    lines
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let entry: EventEntry =
                serde_saphyr::from_str(line).unwrap_or_else(|error| panic!("{line}: {error}"));
            let mut event = Event::new(entry.id, entry.kind, entry.entity, time(&entry.at));
            for tag in entry.tags {
                event = event.with_tag(tag);
            }
            for (name, value) in entry.values {
                event = event.with_value(name, value.value());
            }
            match entry.source {
                Some(source) => event.with_source(source),
                None => event,
            }
        })
        .collect()
}

/// Reads `2026-01-05T10:00:00Z`.
pub fn time(text: &str) -> Timestamp {
    let parts: Vec<i64> = text
        .strip_suffix('Z')
        .unwrap_or_else(|| panic!("{text}: not in UTC"))
        .split(['-', 'T', ':'])
        .map(|part| {
            part.parse()
                .unwrap_or_else(|_| panic!("{text}: not a time"))
        })
        .collect();
    let &[year, month, day, hour, minute, second] = parts.as_slice() else {
        panic!("{text}: not a time");
    };
    let is_leap = |year: i64| (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let months = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days = (1970..year)
        .map(|year| 365 + i64::from(is_leap(year)))
        .sum::<i64>()
        + (1..month)
            .zip(months)
            .map(|(month, days)| days + i64::from(month == 2 && is_leap(year)))
            .sum::<i64>()
        + day
        - 1;
    Timestamp::from_millis((((days * 24 + hour) * 60 + minute) * 60 + second) * 1_000)
}
