#![cfg(feature = "yaml")]

mod common;

use std::fs;
use std::path::PathBuf;

fn directories() -> Vec<PathBuf> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut found: Vec<PathBuf> = fs::read_dir(root)
        .expect("the examples")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

#[test]
fn examples_give_their_expected_results() {
    let directories = directories();
    assert_eq!(directories.len(), 4);
    for directory in directories {
        let example = common::example(&directory);
        let as_of = common::time(&example.expected.as_of);
        let report = example.correlator.run(example.events, as_of).unwrap();
        assert_eq!(
            common::lines(&report),
            common::expected_lines(example.expected),
            "{}",
            directory.display()
        );
    }
}

#[test]
fn the_order_of_events_does_not_matter() {
    for directory in directories() {
        let example = common::example(&directory);
        let as_of = common::time(&example.expected.as_of);
        let mut events = example.events;
        let expected = example.correlator.run(events.clone(), as_of).unwrap();
        let mut seed: u64 = 7;
        for _ in 0..50 {
            for last in (1..events.len()).rev() {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                events.swap(last, (seed >> 33) as usize % (last + 1));
            }
            let report = example.correlator.run(events.clone(), as_of).unwrap();
            assert_eq!(report, expected, "{}", directory.display());
        }
    }
}
