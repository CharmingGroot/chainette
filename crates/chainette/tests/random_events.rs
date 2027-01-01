//! Results of random events with a limited number of listed events and with several threads.

#![cfg(all(feature = "serde", feature = "yaml"))]

use std::collections::BTreeMap;

use chainette::{Correlator, Event, Functions, Number, Report, RuleSet, Timestamp, Topology};
use serde_json::{Map, Value};

const TOPOLOGY: &str = "
origins: [a]
links:
  - [a, feeds, b]
  - [a, feeds, c]
  - [b, feeds, c]
  - [c, feeds, d]
groups:
  line: { one: [a, b], two: [b, c, d] }
";

/// Each occurrence of `LISTED` is replaced by the key or removed.
const RULES: &str = "
context: [z]
weights: [{ kind: x, weight: 2 }, { kind: y, value: v }]
exceptions:
  - { reason: test, rules: [excluded, first], entities: [b] }
rules:
  - id: same-entity
    events:
      - { as: f, kind: x }
      - { as: m, kind: x, count: { gte: 2 } LISTED }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: burst, entity: f, at: f, keep: [v, w] }
  - id: around
    events:
      - { as: m, kind: x, count: { gte: 1 } LISTED }
      - { as: f, kind: x }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, min: -10m, max: 10m }]
    emit: { kind: around, entity: m, keep: [v] }
  - id: shared-tag
    events:
      - { as: f, kind: y }
      - { as: m, kinds: [x, y], count: { gte: 2 } LISTED }
    relate: [{ shared: tag, of: [f, m] }]
    time: [{ from: f, to: m, min: -5m, max: 10m }]
    emit: { kind: shared, entity: f, keep: [w] }
  - id: same-tag
    events:
      - { as: f, kind: y }
      - { as: m, kind: x, count: { gte: 2 } LISTED }
    relate: [{ same: tag, of: [f, m] }]
    time: [{ from: f, to: m, max: 15m }]
    emit: { kind: tagged, entity: f }
  - id: same-tag-and-entity
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [x, y], count: { gte: 2 } LISTED }
    relate: [{ same: entity, of: [f, m] }, { same: tag, of: [f, m] }]
    time: [{ from: f, to: m, max: 20m }]
    emit: { kind: tagged_here, entity: f }
  - id: linked
    events:
      - { as: f, kind: x }
      - { as: m, kind: y, count: { gte: 1 } LISTED }
    relate: [{ linked: feeds, from: f, to: m, hops: 2 }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: fed, entity: f }
  - id: neighbors
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [x, y], count: { gte: 2 } LISTED }
    relate:
      - { same: { group: line }, of: [f, m] }
      - { different: entity, of: [f, m] }
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: neighbors, entity: f }
  - id: two-singles
    events:
      - { as: f, kind: x }
      - { as: g, kind: x }
      - { as: m, kind: y, count: { gte: 1 } LISTED }
      - { as: n, kind: y, count: { gte: 1 } LISTED }
    relate:
      - { linked: feeds, from: f, to: m }
      - { linked: feeds, from: g, to: n }
    time:
      - { from: f, to: g, min: -3m, max: 3m }
      - { from: f, to: m, min: -5m, max: 5m }
      - { from: g, to: n, min: -5m, max: 5m }
    emit: { kind: two, entity: f, keep: [v, w] }
  - id: not-followed
    provisional: true
    events:
      - { as: f, kind: x }
      - { as: m, kind: x, count: { gte: 1 } LISTED }
      - { as: end, kind: z, count: 0 }
    relate: [{ same: entity, of: [f, m, end] }]
    time: [{ from: f, to: m, max: 5m }, { from: f, to: end, max: 20m }]
    emit: { kind: open, entity: f, keep: [w] }
  - id: excluded
    events:
      - { as: f, kind: y }
      - { as: m, kind: y, count: { gte: 1 } LISTED }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: excluded, entity: f }
  - id: created
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [burst, around], count: { gte: 2 } LISTED }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: created, entity: f }
  - id: once
    events:
      - { as: f, kind: x, once: true }
      - { as: g, kind: y, once: true }
      - { as: m, kind: x, count: { gte: 1 } LISTED }
    relate: [{ same: entity, of: [f, g, m] }]
    time: [{ from: f, to: g, max: 10m }, { from: g, to: m, min: -8m, max: 8m }]
    emit: { kind: once, entity: f }
  - id: compared
    events:
      - { as: f, kind: x }
      - { as: m, kind: x, count: { gte: 2, distinct: entity }, sum: { v: { gte: 2 } } LISTED }
      - { as: s, kind: y, count: { gte: 2 }, span: 4m LISTED }
    relate: [{ value: v, of: f, lte: { value: v, of: m } }]
    time: [{ from: f, to: m, max: 10m }, { from: f, to: s, max: 10m }]
    emit: { kind: compared, entity: f }
  - id: distinct
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [x, y], count: { gte: 2, distinct: tag } LISTED }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: distinct, entity: f }
  - id: sum
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [x, y], sum: { v: { gte: 3 } } LISTED }
    relate: [{ same: entity, of: [f, m] }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: sum, entity: f }
  - id: total
    events:
      - { as: f, kind: x }
      - { as: m, kinds: [x, y], count: { gte: 1 } LISTED }
    relate: [{ same: entity, of: [f, m] }, { sum: v, of: m, gt: { value: v, of: f } }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: total, entity: f }
  - id: cut
    events:
      - { as: f, kind: y }
      - { as: m, kind: x, count: { gte: 2 } LISTED }
    relate: [{ cut_off: feeds, from: f, to: m }]
    time: [{ from: f, to: m, min: -5m, max: 10m }]
    emit: { kind: cut, entity: f }
  - id: two-counts
    events:
      - { as: f, kind: y }
      - { as: m, kind: x, count: { gte: 2 } LISTED }
      - { as: n, kinds: [x, z], count: { gte: 1 } LISTED }
    relate:
      - { same: entity, of: [m] }
      - { shared: tag, of: [f, m] }
      - { shared: tag, of: [f, n] }
    time: [{ from: f, to: m, max: 8m }, { from: f, to: n, max: 8m }]
    emit: { kind: counts, entity: f }
  - id: alone
    events:
      - { as: m, kind: x, count: { gte: 2 }, span: 5m LISTED }
    relate: [{ same: entity, of: [m] }]
    emit: { kind: alone, entity: m }
  - id: percent
    events:
      - { as: f, kind: y }
      - { as: m, kind: x, count: { gte: 1 } LISTED }
    relate: [{ same: { group: line }, of: [f, m], min_percent: 50 }]
    time: [{ from: f, to: m, max: 10m }]
    emit: { kind: percent, entity: f }
  - first_match:
      - id: first
        events:
          - { as: f, kind: x }
          - { as: m, kind: x, count: { gte: 4 } LISTED }
        relate: [{ same: entity, of: [f, m] }]
        time: [{ from: f, to: m, max: 10m }]
        emit: { kind: many, entity: f }
      - id: second
        events:
          - { as: f, kind: x }
          - { as: m, kind: x, count: { gte: 1 } LISTED }
        relate: [{ same: entity, of: [f, m] }]
        time: [{ from: f, to: m, max: 10m }]
        emit: { kind: few, entity: f }
  - id: cause-of-burst
    events:
      - { as: c, kind: y }
      - { as: e, kinds: [burst, fed, shared], count: { gte: 1 } }
    relate: [{ linked: feeds, from: c, to: e, hops: 3 }]
    time: [{ from: c, to: e, min: -10m, max: 10m }]
    cause: c
  - id: burst-as-cause
    events:
      - { as: c, kinds: [burst, tagged] }
      - { as: e, kinds: [x, neighbors], count: { gte: 1 } }
    relate: [{ linked: feeds, from: c, to: e }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
";

const LIMIT: usize = 2;

fn correlator(rules: &str, listed: &str) -> Correlator {
    let rules = rules.replace(" LISTED", listed);
    let (rules, _) = RuleSet::from_yaml_files([("", &rules)], Functions::new())
        .unwrap_or_else(|errors| panic!("{errors}"));
    let topology = Topology::from_yaml(TOPOLOGY).unwrap_or_else(|errors| panic!("{errors}"));
    Correlator::new(rules, topology).unwrap_or_else(|errors| panic!("{errors}"))
}

fn minute(minute: i64) -> Timestamp {
    Timestamp::from_millis(minute * 60_000)
}

fn events(random: &mut impl FnMut(usize) -> usize, number: usize) -> Vec<Event> {
    let entity = ["a", "b", "c", "d"][random(4)];
    let events = (0..number).map(|i| {
        let kind = ["x", "x", "x", "y", "y", "z"][random(6)];
        let entity = match random(3) {
            0 => ["a", "b", "c", "d"][random(4)],
            _ => entity,
        };
        let at = minute(random(40) as i64);
        let mut event = Event::new(format!("e{}", (i * 53) % number), kind, entity, at);
        for tag in ["t", "u"] {
            if random(3) == 0 {
                event = event.with_tag(tag);
            }
        }
        for name in ["v", "w"] {
            if random(3) == 0 {
                let number = Number::new(random(5) as f64).expect("a finite number");
                event = event.with_value(name, number);
            }
        }
        match random(8) {
            0 => event.with_source("s1"),
            1 => event.with_source("s2"),
            _ => event,
        }
    });
    events.collect()
}

fn json(report: &Report) -> Map<String, Value> {
    match serde_json::to_value(report) {
        Ok(Value::Object(report)) => report,
        other => panic!("{other:?}"),
    }
}

/// Reduces the lists of the results and adds their length, as the key does.
fn limited(report: &mut Map<String, Value>, limited: &BTreeMap<String, Vec<String>>) -> usize {
    let mut reduced = 0;
    for part in ["created", "provisional", "pending"] {
        for result in report[part].as_array_mut().expect("a list") {
            let rule = result["rule"].as_str().expect("a rule").to_owned();
            let mut count = Map::new();
            for entry in &limited[&rule] {
                let events = result["from"][entry].as_array_mut().expect("a list");
                count.insert(entry.clone(), events.len().into());
                reduced += usize::from(events.len() > LIMIT);
                events.truncate(LIMIT);
            }
            if !count.is_empty() {
                result["count"] = Value::Object(count);
            }
        }
    }
    reduced
}

fn random(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |limit| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    }
}

/// Requires the same conditions for each result, except for the listed events.
fn explanations_agree(all: &Correlator, listed: &Correlator, events: &[Event], as_of: Timestamp) {
    let explainer = |correlator: &'_ Correlator| {
        let report = correlator
            .run(events.to_vec(), as_of)
            .expect("valid events");
        let created = report
            .created()
            .iter()
            .map(|result| result.event().id().to_owned());
        let provisional = report.provisional().iter();
        let provisional = provisional.map(|result| result.event().id().to_owned());
        created.chain(provisional).collect::<Vec<String>>()
    };
    let ids = explainer(listed);
    assert_eq!(ids, explainer(all));
    let all = all.explainer(events.to_vec(), as_of).expect("valid events");
    let listed = listed
        .explainer(events.to_vec(), as_of)
        .expect("valid events");
    for id in ids {
        let explain = |explainer: &chainette::Explainer<'_>| {
            let explanation = explainer.explain_result(&id).expect("a result");
            assert!(explanation.is_match(), "{explanation:?}");
            explanation
        };
        let (expected, explanation) = (explain(&all), explain(&listed));
        assert!(expected.count().is_empty());
        for (name, events) in expected.events() {
            let with_key = &explanation.events()[name];
            match explanation.count().get(name) {
                Some(&count) => {
                    assert_eq!(count, events.len());
                    assert_eq!(*with_key, events[..count.min(LIMIT)]);
                }
                None => assert_eq!(with_key, events),
            }
        }
        let conditions = |of: &chainette::Explanation| {
            let conditions = serde_json::to_value(of).expect("an explanation")["conditions"].take();
            let Value::Array(conditions) = conditions else {
                panic!("{conditions}");
            };
            let mut conditions = conditions.into_iter();
            let other = conditions.by_ref().filter(|one| one["type"] != "events");
            other.collect::<Vec<Value>>()
        };
        assert_eq!(conditions(&explanation), conditions(&expected));
    }
}

#[test]
fn only_the_listed_events_differ() {
    let key = format!(", max_listed_events: {LIMIT}");
    let (all, listed) = (correlator(RULES, ""), correlator(RULES, &key));
    let entries: BTreeMap<String, Vec<String>> = listed
        .rules()
        .rules()
        .iter()
        .map(|rule| {
            let id = rule.id().to_owned();
            let entries = match id.as_str() {
                "two-singles" | "two-counts" => vec!["m", "n"],
                "compared" => vec!["m", "s"],
                "cause-of-burst" | "burst-as-cause" => vec![],
                _ => vec!["m"],
            };
            (id, entries.into_iter().map(str::to_owned).collect())
        })
        .collect();
    let mut random = random(17);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for round in 0..200 {
        let events = events(&mut random, 10 + round % 40);
        let as_of = minute(30 + random(40) as i64);
        if round % 5 == 0 {
            explanations_agree(&all, &listed, &events, as_of);
        }
        let expected = all.run(events.clone(), as_of).expect("valid events");
        let report = listed.run(events, as_of).expect("valid events");
        let (mut expected, mut report) = (json(&expected), json(&report));

        let reduced = limited(&mut expected, &entries);
        *found.entry("reduced".to_owned()).or_default() += reduced;
        for part in ["created", "provisional", "pending", "excluded", "incidents"] {
            let results = report[part].as_array().expect("a list");
            for result in results {
                let rule = result["rule"].as_str().unwrap_or_default();
                *found.entry(format!("{part} {rule}")).or_default() += 1;
            }
        }
        let excluded = expected["excluded"].as_array_mut().expect("a list");
        let with_key = report["excluded"].as_array_mut().expect("a list");
        for (one, other) in excluded.iter_mut().zip(with_key) {
            let events = one["events"].as_array().expect("a list").len();
            assert_eq!(other["count"]["m"], events - 1, "{one} {other}");
            assert_eq!(
                other["events"].as_array().map(Vec::len),
                Some(events.min(LIMIT + 1))
            );
            for result in [one, other] {
                let result = result.as_object_mut().expect("an object");
                result.remove("events");
                result.remove("count");
            }
        }
        for (part, expected) in &expected {
            assert_eq!(report[part], *expected, "{part}, round {round}");
        }
    }
    for rule in entries.keys().filter(|rule| !rule.contains("cause")) {
        let is_found = found.keys().any(|result| result.ends_with(rule.as_str()));
        assert!(is_found, "{rule}: {found:?}");
    }
    assert!(found["reduced"] > 1000, "{found:?}");
    assert!(found["incidents "] > 50, "{found:?}");
}

const BURST: &str = "
rules:
  - id: repeated-restart
    events:
      - { as: first, kind: restart }
      - { as: more, kind: restart, count: { gte: 1 }, max_listed_events: 10 }
    relate: [{ same: entity, of: [first, more] }]
    time: [{ from: first, to: more, max: 10m }]
    emit: { kind: restart_loop, entity: first, at: first }
";

/// Each of 300 servers has two restarts, and `web-0` has further restarts within 5 minutes.
fn burst(further: usize) -> Vec<Event> {
    let at = |i: usize| Timestamp::from_millis(60_000 + (i * 300_000 / further.max(1)) as i64);
    let two = (0..600).map(|i| {
        let at = Timestamp::from_millis((i / 300) as i64 * 60_000);
        Event::new(format!("r{i}"), "restart", format!("web-{}", i % 300), at)
    });
    let further = (0..further).map(|i| Event::new(format!("b{i}"), "restart", "web-0", at(i)));
    two.chain(further).collect()
}

#[test]
fn many_events_of_one_entity_do_not_exceed_the_default_limit() {
    let correlator = correlator(BURST, "");
    let required = |further: usize| {
        let correlator = correlator.clone().with_max_comparisons(1);
        let report = correlator
            .run(burst(further), minute(60))
            .expect("valid events");
        report.skipped()[0]
            .required_comparisons()
            .expect("a number")
    };
    let (once, twice) = (required(5_000), required(10_000));
    assert!(once > 5_000 && twice < 2 * once + 1_000, "{once} {twice}");

    let report = correlator
        .run(burst(5_000), minute(60))
        .expect("valid events");
    assert!(report.skipped().is_empty() && report.unexplained().is_empty());
    let entities = report
        .created()
        .iter()
        .map(|result| result.event().entity());
    assert_eq!(
        entities.collect::<std::collections::BTreeSet<_>>().len(),
        300
    );
    let first = report
        .created()
        .iter()
        .find(|result| result.events()["first"] == ["r0"]);
    let first = first.expect("a result");
    assert_eq!(first.events()["more"].len(), 10);
    assert_eq!(first.count()["more"], 5_001);

    let explainer = correlator
        .explainer(burst(5_000), minute(60))
        .expect("valid events");
    let explanation = explainer
        .explain_result(first.event().id())
        .expect("a result");
    assert!(explanation.is_match());
    assert_eq!(explanation.count(), first.count());
    let found: Vec<&str> = explanation
        .conditions()
        .iter()
        .filter_map(|condition| condition.found())
        .collect();
    assert!(
        found
            .iter()
            .any(|text| text.ends_with(", 10 of 5001 events")),
        "{found:?}"
    );
}

#[test]
fn the_required_comparisons_are_a_minimum() {
    let key = format!(", max_listed_events: {LIMIT}");
    let correlator = correlator(RULES, &key);
    let mut random = random(29);
    let mut skipped = 0;
    for _ in 0..15 {
        let events = events(&mut random, 60);
        let run = |limit| {
            let correlator = correlator.clone().with_max_comparisons(limit);
            correlator
                .run(events.clone(), minute(60))
                .expect("valid events")
        };
        for of in run(40 + random(100) as u64).skipped() {
            let Some(required) = of.required_comparisons() else {
                continue;
            };
            skipped += 1;
            let is_skipped = |report: &Report| {
                let mut rules = report
                    .skipped()
                    .iter()
                    .filter(|one| one.rule() == of.rule());
                rules.any(|one| one.required_comparisons().is_some())
            };
            assert!(is_skipped(&run(required - 1)), "{of}");
        }
    }
    assert!(skipped > 100, "{skipped}");
}

#[test]
fn the_number_of_threads_has_no_effect() {
    let correlator = correlator(RULES, "");
    let mut random = random(17);
    let (mut skipped, mut complete) = (0, 0);
    for _ in 0..150 {
        let number = 20 + random(32);
        let events = events(&mut random, number);
        let as_of = minute(20 + random(40) as i64);
        let limit = [20, 100, 400, 1_000_000][random(4)];
        let correlator = correlator.clone().with_max_comparisons(limit);
        let run = |threads: usize| {
            let correlator = correlator.clone().with_threads(threads);
            let report = correlator.run(events.clone(), as_of).expect("valid events");
            serde_json::to_string(&report).expect("JSON")
        };
        let expected = run(1);
        for threads in [0, 2, 8, 100] {
            assert_eq!(run(threads), expected, "{threads} {limit} {events:?}");
        }
        if expected.contains(r#""skipped":[]"#) {
            complete += 1;
        } else {
            skipped += 1;
        }
    }
    assert!(skipped > 40 && complete > 40, "{skipped} {complete}");
}

/// Each rule uses the events of the previous one, and the rules in between are independent.
#[test]
fn a_rule_waits_for_the_rules_that_create_its_events() {
    let mut rules = String::from("rules:\n");
    for i in 0..30 {
        let kind = if i == 0 {
            "x".to_owned()
        } else {
            format!("k{}", i - 1)
        };
        rules += &format!(
            "  - {{ id: r{i:02}, events: [{{ as: e, kind: {kind} }}], emit: {{ kind: k{i}, entity: e }} }}
  - {{ id: s{i:02}, events: [{{ as: e, kind: x }}], emit: {{ kind: s, entity: e }} }}
"
        );
    }
    let correlator = correlator(&rules, "");
    let events = [Event::new("1", "x", "a", minute(0))];
    let expected = correlator
        .run(events.clone(), minute(1))
        .expect("valid events");
    assert_eq!(expected.created().len(), 60);
    for threads in [2, 8] {
        let correlator = correlator.clone().with_threads(threads);
        let report = correlator.run(events.clone(), minute(1));
        assert_eq!(report.expect("valid events"), expected);
    }
}

#[test]
fn a_panic_in_a_function_continues_in_the_caller() {
    let rules = "
rules:
  - id: a
    events: [{ as: e, kind: x }]
    relate: [{ function: fails, of: [e] }]
    emit: { kind: a, entity: e }
  - { id: b, events: [{ as: e, kind: x }], emit: { kind: b, entity: e } }
  - { id: c, events: [{ as: e, kind: x }], emit: { kind: c, entity: e } }
";
    let functions = Functions::new().with("fails", |_| panic!("the function fails"));
    let rules = RuleSet::from_yaml_with(rules, functions).expect("valid rules");
    let correlator = Correlator::new(rules, Topology::default()).expect("valid rules");
    for threads in [1, 3] {
        let correlator = correlator.clone().with_threads(threads);
        let run = || correlator.run([Event::new("1", "x", "a", minute(0))], minute(1));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        let reason = result.expect_err("a panic");
        assert_eq!(reason.downcast_ref(), Some(&"the function fails"));
    }
}
