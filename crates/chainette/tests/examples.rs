//! The tests of `chainette-cli` compare the results with `expected.yaml`.
#![cfg(all(feature = "json", feature = "yaml"))]

mod common;

use std::fs;

use chainette::Event;

#[test]
fn the_order_of_events_does_not_matter() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let entries = fs::read_dir(root).expect("the examples");
    let paths = entries.map(|entry| entry.expect("an entry").path());
    for directory in paths.filter(|path| path.is_dir()) {
        let (correlator, mut events) = common::example(&directory);
        let as_of = events.iter().map(Event::at).max().unwrap();
        let expected = correlator.run(events.clone(), as_of).unwrap();
        assert!(!expected.created().is_empty());
        let mut seed: u64 = 7;
        for _ in 0..50 {
            for last in (1..events.len()).rev() {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                events.swap(last, (seed >> 33) as usize % (last + 1));
            }
            let report = correlator.run(events.clone(), as_of).unwrap();
            assert_eq!(report, expected, "{}", directory.display());
        }
    }
}
