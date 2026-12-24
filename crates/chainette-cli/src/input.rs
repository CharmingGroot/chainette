use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::Read;
use std::{fs, io};

use chainette::{Correlator, Errors, Event, Number, RuleSet, Timestamp, Topology, Value};
use serde::Deserialize;

/// A line of the event file.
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
    values: BTreeMap<String, serde_json::Value>,
    source: Option<String>,
}

impl EventEntry {
    fn event(self) -> Result<Event, String> {
        let at: Timestamp = self
            .at
            .parse()
            .map_err(|error| format!("`at` is `{}`: {error}", self.at))?;
        let mut event = Event::new(self.id, self.kind, self.entity, at);
        for tag in self.tags {
            event = event.with_tag(tag);
        }
        for (name, value) in self.values {
            let value: Value = match value {
                serde_json::Value::String(text) => text.into(),
                serde_json::Value::Number(number) => number
                    .as_f64()
                    .and_then(Number::new)
                    .ok_or_else(|| format!("the value `{name}` is outside the range of numbers"))?
                    .into(),
                _ => return Err(format!("the value `{name}` is not a text or a number")),
            };
            event = event.with_value(name, value);
        }
        Ok(match self.source {
            Some(source) => event.with_source(source),
            None => event,
        })
    }
}

/// Reads a file, or the standard input if the path is `-`.
pub fn text(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut text = String::new();
        return io::stdin()
            .read_to_string(&mut text)
            .map(|_| text)
            .map_err(|error| format!("standard input: {error}"));
    }
    fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))
}

pub fn rules(path: &str) -> Result<RuleSet, String> {
    RuleSet::from_yaml(&text(path)?).map_err(|errors| located(path, &errors))
}

pub fn topology(path: Option<&str>) -> Result<Topology, String> {
    let Some(path) = path else {
        return Ok(Topology::default());
    };
    Topology::from_yaml(&text(path)?).map_err(|errors| located(path, &errors))
}

pub fn correlator(rules_path: &str, topology_path: Option<&str>) -> Result<Correlator, String> {
    let (rules, topology) = match (rules(rules_path), topology(topology_path)) {
        (Ok(rules), Ok(topology)) => (rules, topology),
        (rules, topology) => {
            let errors: Vec<String> = [rules.err(), topology.err()]
                .into_iter()
                .flatten()
                .collect();
            return Err(errors.join("\n"));
        }
    };
    Correlator::new(rules, topology).map_err(|errors| located(rules_path, &errors))
}

/// Reads events in JSON Lines format. Empty lines are skipped.
pub fn events(path: &str) -> Result<Vec<Event>, String> {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for (number, line) in (1..).zip(text(path)?.lines()) {
        if line.trim().is_empty() {
            continue;
        }
        let entry = serde_json::from_str(line).map_err(|error| {
            let message = error.to_string();
            let position = format!(" at line {} column {}", error.line(), error.column());
            let message = message.strip_suffix(&position).unwrap_or(&message);
            format!("column {}: {message}", error.column())
        });
        match entry.and_then(EventEntry::event) {
            Ok(event) => events.push(event),
            Err(error) => errors.push(format!("{path}:{number}: {error}")),
        }
    }
    if errors.is_empty() {
        Ok(events)
    } else {
        Err(errors.join("\n"))
    }
}

/// Adds the path to each error.
pub fn located<E: Display>(path: &str, errors: &Errors<E>) -> String {
    let lines = errors.as_slice().iter().map(|error| {
        let error = error.to_string();
        match error.strip_prefix("line ") {
            Some(error) => format!("{path}:{error}"),
            None => format!("{path}: {error}"),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}
