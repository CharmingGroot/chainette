//! Reads the files of an example.

use std::fs;
use std::path::Path;

use chainette::{Correlator, Event, EventLines, Functions, RuleSet, Topology};

pub fn example(directory: &Path) -> (Correlator, Vec<Event>) {
    let text = |name: &str| fs::read_to_string(directory.join(name));
    let texts = match fs::read_dir(directory.join("rules")) {
        Ok(entries) => entries
            .map(|entry| fs::read_to_string(entry.expect("an entry").path()).expect("a file"))
            .collect(),
        Err(_) => vec![text("rules.yaml").expect("rules.yaml")],
    };
    let texts = texts.iter().map(|text| ("", text));
    let (rules, _) = RuleSet::from_yaml_files(texts, Functions::new())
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
    let events = EventLines::from_json(events.as_bytes());
    assert_eq!(events.unreadable(), [], "{}", directory.display());
    (correlator, events.events().to_vec())
}
