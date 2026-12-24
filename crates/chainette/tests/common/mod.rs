//! Reads the files of an example.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chainette::{Correlator, Event, Number, RuleSet, Topology, Value};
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

pub fn example(directory: &Path) -> (Correlator, Vec<Event>) {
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
    let correlator = Correlator::new(rules, topology)
        .unwrap_or_else(|errors| panic!("{}: {errors}", directory.display()));
    let events = text("events.jsonl").expect("events.jsonl");
    (correlator, events.lines().map(event).collect())
}

fn event(line: &str) -> Event {
    let entry: EventEntry =
        serde_saphyr::from_str(line).unwrap_or_else(|error| panic!("{line}: {error}"));
    let at = entry.at.parse().expect("a time");
    let mut event = Event::new(entry.id, entry.kind, entry.entity, at);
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
}
