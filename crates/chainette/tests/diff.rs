#![cfg(all(feature = "json", feature = "serde", feature = "yaml"))]

mod common;

use std::fs;
use std::path::Path;

use chainette::{Correlator, Diff, DiffError, EventFile, Report, ReportFile, RuleSet, Topology};
use serde_json::{Value, json};

const FAILURES: &str = "
rules:
  - id: repeated-notice
    events: [{ as: later, kind: job_failed }, { as: earlier, kind: job_failed }]
    relate: [{ same: entity, of: [later, earlier] }]
    time: [{ from: earlier, to: later, min: 1s, max: 1h }]
    emit: { kind: repeated_notice, entity: later, at: later, keep: [notice] }
  - id: failure
    events: [{ as: first, kind: job_failed }, { as: repeated, kind: repeated_notice, count: 0 }]
    relate: [{ same: notice, of: [first, repeated] }]
    time: [{ from: first, to: repeated, max: 0s }]
    emit: { kind: failure, entity: first, at: first }
";

/// Applies rules to events in the form `id minute kind entity`. `notice` is the id.
fn report(rules: &str, as_of: u32, events: &[&str]) -> Report {
    limited(rules, as_of, events, 1_000_000)
}

fn limited(rules: &str, as_of: u32, events: &[&str], comparisons: u64) -> Report {
    let time = |minute: u32| format!("2026-01-05T{:02}:{:02}:00Z", minute / 60, minute % 60);
    let lines = events.iter().map(|event| {
        let [id, minute, kind, entity] = event.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{event}");
        };
        let at = time(minute.parse().unwrap());
        let values = json!({ "notice": id });
        json!({ "id": id, "at": at, "kind": kind, "entity": entity, "values": values }).to_string()
    });
    let lines: Vec<String> = lines.collect();
    let events = EventFile::from_json(lines.join("\n").as_bytes());
    assert_eq!(events.unreadable(), []);
    let rules = RuleSet::from_yaml(rules).unwrap_or_else(|errors| panic!("{errors}"));
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    correlator
        .with_max_comparisons(comparisons)
        .run(events.events().to_vec(), time(as_of).parse().unwrap())
        .unwrap()
}

/// Compares the reports, and requires the same result for their JSON form.
fn diff(previous: &Report, current: &Report) -> Value {
    let diff = Diff::new(&previous.into(), &current.into()).unwrap();
    let read = |report: &Report| -> ReportFile {
        serde_json::from_str(&serde_json::to_string(report).unwrap()).unwrap()
    };
    assert_eq!(Diff::new(&read(previous), &read(current)).unwrap(), diff);
    serde_json::to_value(&diff).unwrap()
}

fn from_json(previous: &Value, current: &Value) -> Value {
    let read = |report: &Value| -> ReportFile { serde_json::from_value(report.clone()).unwrap() };
    let diff = Diff::new(&read(previous), &read(current)).unwrap();
    serde_json::to_value(diff).unwrap()
}

/// Creates a report with results in the form `(rule, id, entity, minute, events)`.
fn created(results: &[(&str, &str, &str, u32, &[&str])]) -> Value {
    let results = results.iter().map(|(rule, id, entity, minute, events)| {
        let at = format!("2026-01-05T10:{minute:02}:00Z");
        json!({
            "rule": rule,
            "event": { "id": id, "kind": "k", "entity": entity, "at": at },
            "from": { "e": events },
        })
    });
    let results: Vec<Value> = results.collect();
    json!({ "as_of": "2026-01-05T12:00:00Z", "created": results })
}

fn removed(id: &str, removal: &str, events: &[&str], reason: Option<&str>) -> Value {
    json!({ "id": id, "type": removal, "events": events, "reason": reason })
}

#[test]
fn a_late_event_does_not_interrupt_a_result() {
    let events = ["e4 130 job_failed j", "e5 135 job_failed j"];
    let previous = report(FAILURES, 140, &events);
    let late = [events[0], events[1], "late 129 job_failed j"];
    let current = report(FAILURES, 150, &late);
    let found = diff(&previous, &current);
    assert_eq!(
        found["results"],
        json!({
            "added": ["repeated-notice#e4+late", "repeated-notice#e5+late"],
            "changed": [{
                "previous": "failure#e4",
                "current": "failure#late",
                "parts": ["id", "at", "events", "decided_at"],
            }],
            "unchanged": ["repeated-notice#e5+e4"],
            "removed": [],
        })
    );
    let back = Diff::new(&(&current).into(), &(&previous).into()).unwrap_err();
    assert!(matches!(back, DiffError::LaterPrevious { .. }));
    assert_eq!(
        back.to_string(),
        "`as_of` of the previous report is 2026-01-05T02:30:00Z, which is later than \
         2026-01-05T02:20:00Z of the current report"
    );
}

#[test]
fn a_report_has_no_differences_from_itself() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut results = 0;
    let mut incidents = 0;
    for entry in fs::read_dir(examples).unwrap() {
        let path = entry.unwrap().path();
        if !path.join("events.jsonl").exists() {
            continue;
        }
        let (correlator, events) = common::example(&path);
        let as_of = events.iter().map(chainette::Event::at).max().unwrap();
        let report = correlator.run(events, as_of).unwrap();
        let found = diff(&report, &report);
        for name in ["results", "incidents"] {
            for list in ["added", "changed", "removed"] {
                assert_eq!(found[name][list], json!([]), "{}", path.display());
            }
        }
        let unchanged = |name: &str| found[name]["unchanged"].as_array().unwrap().len();
        let expected = report.created().len() + report.provisional().len();
        assert_eq!(unchanged("results"), expected);
        assert_eq!(unchanged("incidents"), report.incidents().len());
        results += expected;
        incidents += report.incidents().len();
    }
    assert!(results > 0 && incidents > 0);
}

#[test]
fn a_removed_result_has_a_reason() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: x }, { as: b, kind: y }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: paired, entity: a }
  - id: open
    events: [{ as: p, kind: paired }, { as: e, kind: end, count: 0 }]
    relate: [{ same: entity, of: [p, e] }]
    time: [{ from: p, to: e, max: 10m }]
    emit: { kind: open, entity: p }
";
    let events = ["a 0 x m", "b 1 y m"];
    let previous = report(rules, 30, &events);
    let reasons = |current: &Report| diff(&previous, current)["results"]["removed"].clone();

    let ended = report(rules, 30, &[events[0], events[1], "e 5 end m"]);
    let removal = removed("open#pair#a+b", "not_matched", &[], None);
    assert_eq!(reasons(&ended), json!([removal]));

    let without = report(rules, 30, &["b 1 y m"]);
    let missing = |id| removed(id, "missing_events", &["a"], None);
    let expected = json!([missing("pair#a+b"), missing("open#pair#a+b")]);
    assert_eq!(reasons(&without), expected);

    let skipped = |id| removed(id, "skipped", &[], None);
    let limited = limited(rules, 30, &events, 0);
    let expected = json!([skipped("pair#a+b"), skipped("open#pair#a+b")]);
    assert_eq!(reasons(&limited), expected);

    let excepted =
        format!("{rules}\nexceptions: [{{ rules: [open], entities: [m], reason: maintenance }}]");
    let excepted = report(&excepted, 30, &events);
    let removal = removed("open#pair#a+b", "excluded", &[], Some("maintenance"));
    assert_eq!(reasons(&excepted), json!([removal]));
}

#[test]
fn an_excluded_result_is_connected_through_a_result() {
    let previous = report(FAILURES, 140, &["e4 130 job_failed j"]);
    let excepted =
        format!("{FAILURES}\nexceptions: [{{ rules: [failure], entities: [j], reason: test }}]");
    let current = report(
        &excepted,
        150,
        &["e4 130 job_failed j", "late 129 job_failed j"],
    );
    let removal = removed("failure#e4", "excluded", &[], Some("test"));
    let found = diff(&previous, &current);
    assert_eq!(found["results"]["removed"], json!([removal]));
}

#[test]
fn a_decision_is_a_change() {
    let rules = "
rules:
  - id: open
    provisional: true
    events: [{ as: s, kind: start }, { as: e, kind: end, count: 0 }]
    relate: [{ same: entity, of: [s, e] }]
    time: [{ from: s, to: e, max: 10m }]
    emit: { kind: open, entity: s }
";
    let events = ["s 0 start m"];
    let [early, later, decided] = [5, 6, 30].map(|as_of| report(rules, as_of, &events));
    assert_eq!(
        diff(&early, &later)["results"]["unchanged"],
        json!(["open#s"])
    );
    let changed = json!([{ "previous": "open#s", "current": "open#s", "parts": ["decided"] }]);
    assert_eq!(diff(&early, &decided)["results"]["changed"], changed);
}

#[test]
fn the_effect_of_a_changed_rule_is_listed() {
    let rules = |version: u32, kind: &str, keep: &str| {
        format!(
            "rules: [{{ id: r, version: {version}, events: [{{ as: a, kind: x }}], \
             emit: {{ kind: {kind}, entity: a, keep: [{keep}] }} }}]"
        )
    };
    let events = ["a 0 x m"];
    let previous = report(&rules(1, "k", ""), 5, &events);
    let current = report(&rules(2, "l", "notice"), 5, &events);
    let changed = &diff(&previous, &current)["results"]["changed"][0];
    assert_eq!(changed["parts"], json!(["version", "kind", "values"]));

    let user = "
  - id: user
    events: [{ as: u, kind: k }]
    emit: { kind: z, entity: u }";
    let block = "
rules:
  - id: r
    events: [{ as: a, kind: x }]
    emit: { kind: k, entity: a }";
    let current = report(&format!("{block}{user}"), 5, &events);
    let found = &diff(&previous, &current)["results"];
    assert_eq!(found["changed"][0]["parts"], json!(["used"]));
    assert_eq!(found["added"], json!(["user#r#a"]));
}

#[test]
fn the_result_with_the_most_common_events_is_continued() {
    let found = from_json(
        &created(&[
            ("r", "p1", "m", 1, &["a", "b", "c"]),
            ("r", "p2", "m", 2, &["c", "d"]),
            ("r", "p3", "m", 3, &["x"]),
            ("s", "p4", "m", 4, &["y"]),
        ]),
        &created(&[
            ("r", "c1", "m", 1, &["c", "d", "e"]),
            ("r", "c2", "m", 2, &["b"]),
            ("r", "c3", "m", 3, &["a"]),
            ("r", "c4", "n", 4, &["y"]),
        ]),
    );
    let pairs = found["results"]["changed"].as_array().unwrap();
    let pairs = pairs
        .iter()
        .map(|pair| (pair["previous"].as_str(), pair["current"].as_str()));
    let pairs: Vec<_> = pairs.collect();
    assert_eq!(pairs, [(Some("p2"), Some("c1")), (Some("p1"), Some("c2"))]);
    assert_eq!(found["results"]["added"], json!(["c3", "c4"]));
    let expected = json!([
        removed("p3", "missing_events", &["x"], None),
        removed("p4", "not_matched", &[], None),
    ]);
    assert_eq!(found["results"]["removed"], expected);
}

#[test]
fn a_connection_through_a_result_requires_the_same_rule_and_entity() {
    let previous = created(&[
        ("r", "p1", "m", 1, &["a"]),
        ("r", "p2", "m", 2, &["b"]),
        ("r", "p3", "n", 3, &["c"]),
    ]);
    let current = |of: &'static [&'static str]| {
        created(&[
            ("link", "all", "z", 0, of),
            ("r", "c1", "m", 5, &["d"]),
            ("r", "c2", "m", 6, &["e"]),
            ("s", "c3", "n", 7, &["f"]),
        ])
    };
    let pairs = |found: &Value| {
        let changed = found["results"]["changed"].as_array().unwrap();
        let pairs = changed
            .iter()
            .map(|pair| format!("{} {}", pair["previous"], pair["current"]).replace('"', ""));
        pairs.collect::<Vec<_>>()
    };
    let all = from_json(&previous, &current(&["a", "b", "c", "d", "e", "f"]));
    assert_eq!(pairs(&all), ["p1 c1", "p2 c2"]);
    let some = from_json(&previous, &current(&["b", "e"]));
    assert_eq!(pairs(&some), ["p2 c2"]);
    assert_eq!(pairs(&from_json(&previous, &current(&["a", "b"]))), [""; 0]);

    let mut nearest = current(&["a", "b", "d", "e"]);
    let small = created(&[("link", "small", "z", 1, &["a", "e"])]);
    let small = small["created"][0].clone();
    nearest["created"].as_array_mut().unwrap().push(small);
    assert_eq!(pairs(&from_json(&previous, &nearest)), ["p2 c1", "p1 c2"]);
}

#[test]
fn an_incident_continues_the_one_with_the_most_common_events() {
    let rules = "
rules:
  - id: peak-slows
    events: [{ as: p, kind: peak }, { as: s, kind: slow, count: { gte: 1 } }]
    relate: [{ same: entity, of: [p, s] }]
    time: [{ from: p, to: s, max: 10m }]
    cause: p
";
    let events = [
        "p1 10 peak m",
        "s1 11 slow m",
        "s2 12 slow m",
        "p2 40 peak n",
        "s3 41 slow n",
    ];
    let previous = report(rules, 50, &events);
    let mut more = events.to_vec();
    more.extend(["p0 9 peak m", "s4 13 slow m"]);
    let found = diff(&previous, &report(rules, 60, &more));
    let changed = &found["incidents"]["changed"];
    assert_eq!(changed.as_array().unwrap().len(), 1);
    assert_eq!(changed[0]["previous"], "p1");
    let parts = changed[0]["parts"].as_array().unwrap();
    assert!(parts.contains(&json!("causes")) && parts.contains(&json!("events")));
    assert!(parts.contains(&json!("links")));
    assert_eq!(found["incidents"]["unchanged"], json!(["p2"]));

    let removal = |current: &Report| diff(&previous, current)["incidents"]["removed"].clone();
    let without = report(rules, 60, &events[..3]);
    let missing = removed("p2", "missing_events", &["p2", "s3"], None);
    assert_eq!(removal(&without), json!([missing]));
    let changed_time = [
        "p1 10 peak m",
        "s1 11 slow m",
        "s2 12 slow m",
        "p2 42 peak n",
        "s3 41 slow n",
    ];
    let not_matched = removed("p2", "not_matched", &[], None);
    assert_eq!(
        removal(&report(rules, 60, &changed_time)),
        json!([not_matched])
    );
    let excepted = format!("{rules}\nexceptions: [{{ entities: [n], reason: test }}]");
    let excluded = removed("p2", "excluded", &[], Some("test"));
    assert_eq!(removal(&report(&excepted, 60, &events)), json!([excluded]));
    let skipped = |id| removed(id, "skipped", &[], None);
    let current = limited(rules, 60, &events, 0);
    assert_eq!(removal(&current), json!([skipped("p1"), skipped("p2")]));
}

#[test]
fn an_incident_without_an_event_of_the_cause_has_no_missing_cause() {
    let incident = |cause: &str, events: &[&str]| {
        let cause =
            json!({ "id": cause, "kind": "k", "entity": "e", "at": null, "events": events });
        let incident = json!({ "causes": [cause], "tied": 1, "events": events, "links": [] });
        json!({ "as_of": "2026-01-05T12:00:00Z", "incidents": [incident] })
    };
    let mut current = json!({ "as_of": "2026-01-05T12:00:00Z", "unexplained": ["u"] });
    let previous = incident("k@e#u", &["u"]);
    let found = from_json(&previous, &current);
    let expected = json!([removed("k@e#u", "not_matched", &[], None)]);
    assert_eq!(found["incidents"]["removed"], expected);
    current = incident("k@e#t", &["t", "u"]);
    let changed = json!([{
        "previous": "k@e#u", "current": "k@e#t", "parts": ["id", "causes", "events"],
    }]);
    assert_eq!(
        from_json(&previous, &current)["incidents"]["changed"],
        changed
    );
}

#[test]
fn reports_of_other_versions_and_parsers_are_accepted() {
    let as_of = json!({ "as_of": "2026-01-05T12:00:00Z" });
    let empty = json!({ "added": [], "changed": [], "unchanged": [], "removed": [] });
    let expected = json!({ "results": empty, "incidents": empty });
    assert_eq!(from_json(&as_of, &as_of), expected);

    let result = |load: Value, version: Option<u32>| {
        json!({ "as_of": "2026-01-05T12:00:00Z", "created": [{
            "rule": "r", "version": version, "from": { "e": ["a"] }, "later_key": 1,
            "event": {
                "id": "r#a", "kind": "k", "entity": "m", "at": "2026-01-05T10:00:00Z",
                "values": { "load": load },
            },
        }]})
    };
    let unchanged = |found: &Value| found["results"]["unchanged"] == json!(["r#a"]);
    let first = result(json!(0.3), None);
    assert!(unchanged(&from_json(
        &first,
        &result(json!(0.1 + 0.2), Some(2))
    )));
    assert!(!unchanged(&from_json(
        &first,
        &result(json!(0.300_001), None)
    )));
    assert!(!unchanged(&from_json(&first, &result(json!("0.3"), None))));

    let error = |text: &str| {
        serde_json::from_str::<ReportFile>(text)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(error("{}"), "missing field `as_of` at line 1 column 2");
    assert_eq!(
        error(r#"{"as_of": "10:00"}"#),
        "`10:00`: expected a time with an offset, such as 2026-01-05T10:00:00Z at line 1 column 18"
    );
}

#[test]
fn the_number_of_connections_is_limited() {
    let results = |side: &str| {
        let results = (0..4000).map(|number| {
            json!({
                "rule": "r", "from": { "e": ["a"] },
                "event": {
                    "id": format!("{side}{number}"), "kind": "k", "entity": "m",
                    "at": "2026-01-05T10:00:00Z",
                },
            })
        });
        let results: Vec<Value> = results.collect();
        let report = json!({ "as_of": "2026-01-05T12:00:00Z", "created": results });
        serde_json::from_value::<ReportFile>(report).unwrap()
    };
    let error = Diff::new(&results("p"), &results("c")).unwrap_err();
    assert_eq!(error, DiffError::TooManyEvents);
    let same = Diff::new(&results("p"), &results("p")).unwrap();
    assert_eq!(same.results().unchanged().len(), 4000);
}

#[test]
fn results_are_connected_in_the_order_of_time() {
    let pairs = |previous: &Value, current: &Value| {
        let found = from_json(previous, current);
        let changed = found["results"]["changed"].as_array().unwrap().clone();
        let pairs = changed
            .iter()
            .map(|pair| format!("{} {}", pair["previous"], pair["current"]).replace('"', ""));
        pairs.collect::<Vec<_>>()
    };
    let common: &[&str] = &["a"];
    let previous = created(&[
        ("r", "late", "m", 9, common),
        ("r", "early", "m", 1, common),
    ]);
    let current = created(&[("r", "c", "m", 5, common)]);
    assert_eq!(pairs(&previous, &current), ["early c"]);

    let previous = created(&[
        ("r", "late", "m", 9, &["a"]),
        ("r", "early", "m", 1, &["b"]),
        ("r", "other", "n", 2, &["e"]),
    ]);
    let current = created(&[
        ("link", "all", "z", 0, &["a", "b", "c", "d", "e"]),
        ("r", "second", "m", 8, &["c"]),
        ("r", "first", "m", 2, &["d"]),
    ]);
    assert_eq!(pairs(&previous, &current), ["late second", "early first"]);
    let current = created(&[
        ("link", "all", "z", 0, &["a", "b", "d"]),
        ("r", "first", "m", 2, &["d"]),
    ]);
    assert_eq!(pairs(&previous, &current), ["early first"]);
}

#[test]
fn an_exception_can_apply_to_several_previous_results() {
    let previous = created(&[
        ("r", "p1", "m", 1, &["a"]),
        ("r", "p2", "m", 2, &["b"]),
        ("r", "p3", "n", 3, &["c"]),
    ]);
    let mut current = created(&[("link", "all", "z", 0, &["a", "b", "c", "d"])]);
    current["excluded"] = json!([{
        "rule": "r", "version": 1, "reason": "test", "entity": "m", "at": null, "events": ["d"],
    }]);
    let expected = json!([
        removed("p1", "excluded", &[], Some("test")),
        removed("p2", "excluded", &[], Some("test")),
        removed("p3", "not_matched", &[], None),
    ]);
    let found = from_json(&previous, &current);
    assert_eq!(found["results"]["removed"], expected);
}

#[test]
fn an_event_in_any_part_of_the_report_is_not_missing() {
    let previous = created(&[("r", "p", "m", 1, &["a", "b"])]);
    let cause = |id| json!({ "id": id, "kind": "k", "entity": "e", "at": null, "events": ["x"] });
    let incident = |cause: Value, event| json!({ "causes": [cause], "tied": 1, "events": [event], "links": [] });
    let excluded = json!({ "rule": "s", "reason": "test", "entity": "m", "events": ["a"] });
    let pending = json!({ "rule": "s", "until": "2026-01-05T13:00:00Z", "from": { "e": ["a"] } });
    for (name, part) in [
        ("incidents", incident(cause("x"), "a")),
        ("incidents", incident(cause("a"), "x")),
        ("excluded", excluded),
        ("pending", pending),
        ("unexplained", json!("a")),
    ] {
        let current = json!({ "as_of": "2026-01-05T12:00:00Z", name: [part] });
        let found = from_json(&previous, &current);
        let expected = json!([removed("p", "missing_events", &["b"], None)]);
        assert_eq!(found["results"]["removed"], expected, "{name}");
    }
}

#[test]
fn each_part_of_a_result_and_an_incident_is_compared() {
    let result = |entity: &str, until: &str| {
        json!({ "as_of": "2026-01-05T12:00:00Z", "provisional": [{
            "rule": "r", "version": 1, "until": until, "from": { "e": ["a"] },
            "event": { "id": "p", "kind": "k", "entity": entity, "at": "2026-01-05T11:00:00Z" },
        }]})
    };
    let until = ["2026-01-05T12:10:00Z", "2026-01-05T12:20:00Z"];
    let parts = |previous: &Value, current: &Value, name: &str| {
        from_json(previous, current)[name]["changed"][0]["parts"].clone()
    };
    let previous = result("m", until[0]);
    let found = parts(&previous, &result("n", until[0]), "results");
    assert_eq!(found, json!(["entity"]));
    let found = parts(&previous, &result("m", until[1]), "results");
    assert_eq!(found, json!(["until"]));

    let incident = |tied: usize| {
        let cause = |id| {
            json!({
                "id": id, "kind": "k", "entity": "m", "at": "2026-01-05T11:00:00Z",
                "events": ["a"],
            })
        };
        json!({ "as_of": "2026-01-05T12:00:00Z", "incidents": [{
            "causes": [cause("c"), cause("d")], "tied": tied, "events": ["a"], "links": [],
        }]})
    };
    assert_eq!(
        parts(&incident(2), &incident(1), "incidents"),
        json!(["tied"])
    );
}

#[test]
fn a_result_of_a_disabled_rule_is_removed_with_the_reason() {
    let rules = |key: &str| {
        format!(
            "
rules:
  - {{ id: down, {key} events: [{{ as: a, kind: down }}], emit: {{ kind: noted, entity: a }} }}
  - id: cause
    {}
    events: [{{ as: a, kind: down }}, {{ as: b, kind: lost }}]
    time: [{{ from: a, to: b, max: 5m }}]
    cause: a
",
            key.trim_end_matches(',')
        )
    };
    let events = ["a 0 down x", "b 1 lost x"];
    let (previous, current) = (rules(""), rules("enabled: false,"));
    let found = diff(
        &report(&previous, 30, &events),
        &report(&current, 30, &events),
    );
    assert_eq!(
        found["results"]["removed"],
        json!([removed("down#a", "disabled", &[], None)])
    );
    assert_eq!(found["incidents"]["removed"][0]["type"], "disabled");
}

#[test]
fn the_number_of_events_that_are_not_listed_is_compared() {
    let rules = "
rules:
  - id: repeated
    events:
      - { as: first, kind: jam }
      - { as: more, kind: jam, count: { gte: 1 }, max_listed_events: 1 }
    relate: [{ same: entity, of: [first, more] }]
    time: [{ from: first, to: more, max: 10m }]
    emit: { kind: repeated, entity: first, at: first }
";
    let events = ["a 0 jam p", "b 5 jam p", "c 9 jam p"];
    let run = |events: &[&str]| limited(rules, 60, events, 1000);
    let changed = diff(&run(&events[..2]), &run(&events));
    let changed = &changed["results"]["changed"];
    assert_eq!(changed[0]["parts"], json!(["events"]), "{changed}");
    assert_eq!(
        diff(&run(&events), &run(&events))["results"]["changed"],
        json!([])
    );
}
