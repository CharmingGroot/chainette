#![cfg(feature = "yaml")]

use chainette::{Correlator, Event, Number, RuleSet, Timestamp, Topology};

const TOPOLOGY: &str = "
links: [[web, uses, db]]
groups: { site: { east: [db] } }
";

/// Creates an event from `id minute kind entity`, `#tag` and `name=value`. A value in
/// quotes is a text.
fn event(line: &str) -> Event {
    let mut parts = line.split(' ');
    let mut next = || parts.next().unwrap();
    let (id, minute, kind, entity) = (next(), next(), next(), next());
    let at = Timestamp::from_millis(minute.parse::<i64>().unwrap() * 60_000);
    let mut event = Event::new(id, kind, entity, at);
    for part in parts {
        if let Some(tag) = part.strip_prefix('#') {
            event = event.with_tag(tag);
            continue;
        }
        let (name, value) = part.split_once('=').unwrap();
        event = match value.parse() {
            Ok(number) => event.with_value(name, Number::new(number).unwrap()),
            Err(_) => event.with_value(name, value.trim_matches('"')),
        };
    }
    event
}

/// Returns the warnings for one rule.
fn warnings(rule: &str, events: &[&str]) -> Vec<String> {
    let rules = RuleSet::from_yaml(&format!("rules:\n  - id: r\n{rule}")).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(TOPOLOGY).unwrap()).unwrap();
    let mut events: Vec<Event> = events.iter().map(|line| event(line)).collect();
    let as_of = Timestamp::from_millis(100 * 60_000);
    let report = correlator.run(events.clone(), as_of).unwrap();
    events.reverse();
    assert_eq!(correlator.run(events, as_of).unwrap(), report);
    report.warnings().iter().map(ToString::to_string).collect()
}

fn assert_warnings(rule: &str, events: &[&str], expected: &[&str]) {
    assert_eq!(warnings(rule, events), expected, "{rule}{events:?}");
}

#[test]
fn an_entity_without_links_is_reported_for_each_entry() {
    let linked = "
    events: [{ as: d, kind: down }, { as: s, kind: slow, count: { gte: 1 } }]
    relate: [{ linked: uses, from: s, to: d }]
    time: [{ from: d, to: s, max: 10m }]
    cause: d
";
    assert_warnings(linked, &["1 0 down db", "2 1 slow web", "3 1 other x"], &[]);
    assert_warnings(linked, &[], &[]);
    let events = [
        "1 0 down DB",
        "2 3 slow Web",
        "3 1 slow web2",
        "4 1 slow web",
    ];
    let expected = [
        "rule `r`, entry `d`: the topology does not contain the entity `DB` (event `1`)",
        "rule `r`, entry `s`: the topology does not contain the entity `web2` \
         (2 events, first `3`)",
    ];
    assert_warnings(linked, &events, &expected);

    let same = "
    events: [{ as: s, kind: slow, count: { gte: 1 }, span: 1m }]
    relate: [{ same: entity, of: [s] }]
    emit: { kind: z, entity: s }
";
    assert_warnings(same, &events, &[]);
}

#[test]
fn a_number_in_a_text_is_reported() {
    let limit = "
    events: [{ as: s, kind: slow, value: { ms: { gt: 5 } } }]
    emit: { kind: z, entity: s }
";
    assert_warnings(
        limit,
        &["1 0 slow a ms=9", "2 0 slow a", "3 0 slow a ms=1"],
        &[],
    );
    let expected =
        ["rule `r`, entry `s`: the value `ms` is a text instead of a number (event `2`)"];
    assert_warnings(
        limit,
        &["1 0 slow a ms=9", "2 0 slow a ms=\"9\""],
        &expected,
    );

    let sum = "
    events: [{ as: p, kind: paid, sum: { price: { gte: 5 } }, span: 1h }]
    emit: { kind: z, entity: p }
";
    let expected = [
        "rule `r`, entry `p`: the value `price` is a text instead of a number \
         (2 events, first `1`)",
    ];
    let events = [
        "2 1 paid a price=\"3\"",
        "1 1 paid a price=\"3\"",
        "3 1 paid a price=3",
    ];
    assert_warnings(sum, &events, &expected);
}

#[test]
fn a_field_that_no_event_has_is_reported_once() {
    let rule = "
    events:
      - { as: a, kind: a, value: { load: { gt: 5 } } }
      - { as: b, kind: b, count: { gte: 1, distinct: user } }
    relate:
      - { same: order, of: [a, b] }
      - { same: tag, of: [a, b] }
      - { same: { group: site }, of: [a, b] }
      - { different: order, of: [a, b] }
    time: [{ from: a, to: b, max: 1h }]
    emit: { kind: z, entity: a }
";
    let expected = ["rule `r`, entry `a`: no event has the value `load` (event `1`)"];
    assert_warnings(rule, &["1 0 a db"], &expected);
    let expected = [
        "rule `r`, entry `a`: no event has the value `order` (event `1`)",
        "rule `r`, entry `a`: no event has a tag (event `1`)",
        "rule `r`, entry `b`: no event has a tag (2 events, first `2`)",
        "rule `r`, entry `b`: no entity belongs to a group of kind `site` (2 events, first `2`)",
        "rule `r`, entry `b`: no event has the value `user` (2 events, first `2`)",
    ];
    let events = ["1 0 a db load=9", "2 1 b web order=\"x\"", "3 1 b web"];
    assert_warnings(rule, &events, &expected);
    let events = [
        "1 0 a db load=9 order=\"x\" #t",
        "2 1 b web order=\"x\"",
        "3 1 b db user=\"u\" #t",
    ];
    assert_warnings(rule, &events, &[]);

    let peers = "
    events:
      - as: v
        kind: v
        value: { mm: { peers: { group: site, ratio: { gte: 2 }, count: { gte: 1 }, within: 1m } } }
    emit: { kind: z, entity: v }
";
    let expected = ["rule `r`, entry `v`: no entity belongs to a group of kind `site` (event `1`)"];
    assert_warnings(peers, &["1 0 v web mm=9"], &expected);
    assert_warnings(peers, &["1 0 v web mm=9", "2 0 v db mm=9"], &[]);
}

#[test]
fn the_same_value_as_a_number_and_a_text_is_reported() {
    let rule = "
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    relate: [{ same: order, of: [a, b] }]
    time: [{ from: a, to: b, max: 1h }]
    emit: { kind: z, entity: a }
";
    let expected =
        ["rule `r`: the value `order` contains `7` as a number and as a text (event `1`)"];
    let events = ["1 0 a x order=7", "2 0 b x order=\"7\"", "3 0 b x order=8"];
    assert_warnings(rule, &events, &expected);
    let events = [
        "1 0 a x order=7",
        "2 0 b x order=\"8\"",
        "3 0 c x order=\"7\"",
    ];
    assert_warnings(rule, &events, &[]);
}

#[test]
fn a_kept_value_that_no_matched_event_has_is_reported() {
    let rule = "
    events: [{ as: a, kind: a }]
    emit: { kind: z, entity: a, keep: [order, ordr] }
";
    let expected = [
        "rule `r`: no matched event has the value `ordr`, which `keep` contains \
         (2 events, first `r#1`)",
    ];
    assert_warnings(rule, &["1 0 a x order=7", "2 0 a x"], &expected);
    assert_warnings(rule, &["1 0 b x"], &[]);
}
