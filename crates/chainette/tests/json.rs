#![cfg(all(feature = "serde", feature = "yaml"))]

use chainette::{Correlator, Event, Number, RuleSet, Topology};
use serde_json::json;

#[test]
fn a_report_and_its_parts_have_the_same_form() {
    let rules = RuleSet::from_yaml(
        "
settings: { ratio: 2.5, accounts: 1, window: 300s, large: 1e300 }
ignore: [{ same: account, above: $accounts }]
rules:
  - id: shared
    events: [{ as: a, kind: slow, count: { gte: 2 }, span: $window }]
    relate: [{ same: account, of: [a] }]
    emit: { kind: shared, entity: a }
  - id: overload
    events: [{ as: o, kind: peak }, { as: s, kind: slow, count: { gte: 1 } }]
    time: [{ from: o, to: s, max: 10m }]
    cause: o
  - id: noted
    events: [{ as: o, kind: peak, value: { load: { gte: $ratio, lt: $large } } }]
    emit: { kind: noted, entity: o, keep: [load, unit] }
  - id: no-end
    provisional: true
    events: [{ as: o, kind: peak }, { as: e, kind: end, count: 0 }]
    time: [{ from: o, to: e, max: 1h }]
    emit: { kind: no_end, entity: o }
",
    )
    .unwrap();
    let topology =
        Topology::from_yaml("{ dependent: { uses: from }, links: [[web, uses, db]] }").unwrap();
    let time = |text: &str| text.parse().unwrap();
    let load = Number::new(2.5).unwrap();
    let peak = Event::new("p", "peak", "db", time("2026-01-05T10:00:00Z"));
    let slow = |id: &str| {
        let event = Event::new(id, "slow", "web", time("2026-01-05T10:02:00.5Z"));
        event.with_value("account", "7")
    };
    let events = [
        peak.with_value("load", load).with_value("unit", "GB"),
        slow("s1"),
        slow("s2"),
    ];
    let correlator = Correlator::new(rules, topology).unwrap();
    let as_of = time("2026-01-05T10:30:00Z");
    let report = correlator.run(events, as_of).unwrap();
    assert_eq!(report.as_of(), as_of);

    let without = serde_json::to_value(&report).unwrap();
    assert_eq!(without["impacts"], json!([]));
    let report = report.with_impacts(correlator.topology());
    let found = serde_json::to_value(&report).unwrap();
    let expected = json!({
        "as_of": "2026-01-05T10:30:00Z",
        "incidents": [{
            "causes": [{
                "id": "p", "kind": "peak", "entity": "db", "at": "2026-01-05T10:00:00Z",
                "events": ["s1", "s2"],
                "weight": null,
            }],
            "tied": 1,
            "events": ["s1", "s2"],
            "links": [
                { "cause": "p", "effect": "s1", "rule": "overload", "version": 1 },
                { "cause": "p", "effect": "s2", "rule": "overload", "version": 1 },
            ],
            "prefer_largest": null,
            "weight": null,
        }],
        "impacts": [{ "entity": "db", "lost": [], "dependent": ["web"], "rerouted": [] }],
        "created": [{
            "rule": "noted",
            "version": 1,
            "event": {
                "id": "noted#p", "kind": "noted", "entity": "db", "at": "2026-01-05T10:00:00Z",
                "values": { "load": 2.5, "unit": "GB" },
            },
            "decided_at": "2026-01-05T10:00:00Z",
            "from": { "o": ["p"] },
            "used": false,
        }],
        "provisional": [{
            "rule": "no-end",
            "version": 1,
            "event": {
                "id": "no-end#p", "kind": "no_end", "entity": "db", "at": "2026-01-05T11:00:00Z",
                "values": {},
            },
            "until": "2026-01-05T11:00:00Z",
            "from": { "e": [], "o": ["p"] },
        }],
        "pending": [{
            "rule": "no-end", "version": 1, "until": "2026-01-05T11:00:00Z",
            "from": { "e": [], "o": ["p"] },
        }],
        "excluded": [],
        "unexplained": [],
        "ignored": [{ "field": "value `account`", "value": "7", "events": 2 }],
        "settings": { "accounts": 1, "large": 1e300, "ratio": 2.5, "window": "5m" },
        "skipped": [],
        "disabled": [],
        "invalid_events": [],
        "warnings": [],
    });
    assert_eq!(found, expected);
    let incident = serde_json::to_value(&report.incidents()[0]).unwrap();
    assert_eq!(incident, expected["incidents"][0]);
    let finding = serde_json::to_value(&report.created()[0]).unwrap();
    assert_eq!(finding, expected["created"][0]);
}
