#![cfg(feature = "yaml")]

use std::collections::{BTreeMap, BTreeSet};

use chainette::{
    Cause, Correlator, Event, EventError, Excluded, Finding, Functions, Incident, Number,
    Provisional, Report, RuleSet, SkipReason, Skipped, Timestamp, Topology, Value,
};

fn minute(minute: i64) -> Timestamp {
    Timestamp::from_millis(minute * 60_000)
}

/// Reads `id minute kind entity`, then tags as `#tag`, values as `name=value`
/// and the record as `@source`.
fn event(line: &str) -> Event {
    let mut words = line.split_whitespace();
    let mut next = || words.next().expect("id, minute, kind and entity");
    let (id, at, kind, entity) = (next(), next(), next(), next());
    let event = Event::new(id, kind, entity, minute(at.parse().expect("a minute")));
    words.fold(event, |event, word| {
        if let Some(tag) = word.strip_prefix('#') {
            return event.with_tag(tag);
        }
        if let Some(source) = word.strip_prefix('@') {
            return event.with_source(source);
        }
        let (name, value) = word.split_once('=').expect("name=value");
        match value.parse().ok().and_then(Number::new) {
            Some(number) => event.with_value(name, number),
            None => event.with_value(name, value),
        }
    })
}

fn run_in(topology: &str, rules: &str, events: &[&str], as_of: i64) -> Report {
    run_with(Functions::new(), topology, rules, events, as_of)
}

fn run_with(
    functions: Functions,
    topology: &str,
    rules: &str,
    events: &[&str],
    as_of: i64,
) -> Report {
    let rules =
        RuleSet::from_yaml_with(rules, functions).unwrap_or_else(|errors| panic!("{errors}"));
    let topology = Topology::from_yaml(topology).unwrap_or_else(|errors| panic!("{errors}"));
    let correlator = Correlator::new(rules, topology).unwrap_or_else(|errors| panic!("{errors}"));
    let run = |correlator: &Correlator| {
        correlator
            .run(events.iter().map(|line| event(line)), minute(as_of))
            .unwrap_or_else(|errors| panic!("{errors}"))
    };
    let report = run(&correlator);
    assert_eq!(run(&correlator.with_threads(3)), report);
    report
}

/// Each finding as `entity@minute: ids`, with the events in the order of
/// their names.
fn found(report: &Report) -> Vec<String> {
    report
        .created()
        .iter()
        .map(|finding| {
            let event = finding.event();
            let ids: Vec<&str> = finding
                .events()
                .values()
                .flatten()
                .map(String::as_str)
                .collect();
            let at = event.at().as_millis() / 60_000;
            format!("{}@{at}: {}", event.entity(), ids.join(" "))
        })
        .collect()
}

fn run(rules: &str, events: &[&str]) -> Vec<String> {
    found(&run_in("{}", rules, events, 10_000))
}

#[test]
fn absence_is_confirmed_after_the_time_limit() {
    let rules = "
rules:
  - id: no-reply
    events: [{ as: ask, kind: ask }, { as: reply, kind: reply, count: 0 }]
    relate: [{ same: entity, of: [ask, reply] }]
    time: [{ from: ask, to: reply, max: 10m }]
    emit: { kind: no_reply, entity: ask }
";
    let asked = ["a1 5 ask x"];
    assert!(found(&run_in("{}", rules, &asked, 14)).is_empty());
    assert_eq!(found(&run_in("{}", rules, &asked, 15)), ["x@15: a1"]);
    assert!(run(rules, &["a1 5 ask x", "r1 15 reply x"]).is_empty());
    assert_eq!(run(rules, &["a1 5 ask x", "r1 16 reply x"]), ["x@15: a1"]);
    assert_eq!(run(rules, &["a1 5 ask x", "r1 6 reply y"]), ["x@15: a1"]);
}

/// The second rule must not take a finding as absent that a later evaluation
/// would still create.
#[test]
fn the_result_is_independent_of_the_evaluation_time() {
    let rules = "
rules:
  - id: no-reply
    events: [{ as: ask, kind: ask }, { as: reply, kind: reply, count: 0 }]
    time: [{ from: ask, to: reply, max: 10m }]
    emit: { kind: no_reply, entity: ask }
  - id: quiet
    events: [{ as: start, kind: start }, { as: none, kind: no_reply, count: 0 }]
    time: [{ from: start, to: none, max: 12m }]
    emit: { kind: all_replied, entity: start }
";
    let events = ["a1 5 ask x", "s1 5 start x"];
    assert!(found(&run_in("{}", rules, &events, 14)).is_empty());
    for as_of in [15, 17, 10_000] {
        assert_eq!(
            found(&run_in("{}", rules, &events, as_of)),
            ["x@15: a1"],
            "{as_of}"
        );
    }
}

#[test]
fn a_created_event_can_have_the_time_of_an_entry() {
    let rules = "
rules:
  - id: overload
    events: [{ as: peak, kind: peak }, { as: slow, kind: slow, count: { gte: 2 } }]
    time: [{ from: peak, to: slow, max: 10m }]
    emit: { kind: overload, entity: peak, at: peak }
  - id: caused-by-job
    events: [{ as: job, kind: job }, { as: o, kind: overload }]
    time: [{ from: job, to: o, max: 5m }]
    emit: { kind: heavy_job, entity: job }
";
    let events = ["j 58 job x", "p 60 peak db", "s1 64 slow w", "s2 68 slow w"];
    assert!(found(&run_in("{}", rules, &events[..3], 67)).is_empty());
    let report = run_in("{}", rules, &events, 100);
    assert_eq!(found(&report), ["db@60: p s1 s2", "x@68: j overload#p"]);
    let decided: Vec<_> = report
        .created()
        .iter()
        .map(|one| one.decided_at())
        .collect();
    assert_eq!(decided, [minute(68), minute(68)]);
    let without = rules.replace(", at: peak", "");
    assert_eq!(run(&without, &events), ["db@68: p s1 s2"]);
}

/// The event with the kind `overload` has the time of the peak, and other rules
/// must not take it as absent before the last possible decision.
#[test]
fn the_absence_of_an_event_with_an_earlier_time_is_confirmed_after_its_decision() {
    let rules = "
rules:
  - id: overload
    events: [{ as: peak, kind: peak }, { as: slow, kind: slow }]
    time: [{ from: peak, to: slow, max: 10m }]
    emit: { kind: overload, entity: peak, at: peak }
  - id: harmless
    events: [{ as: job, kind: job }, { as: o, kind: overload, count: 0 }]
    time: [{ from: job, to: o, max: 5m }]
    emit: { kind: harmless_job, entity: job }
";
    let events = ["j 0 job x", "p 4 peak db", "s 13 slow w"];
    for as_of in [5, 12, 14, 15, 100] {
        let found = found(&run_in(
            "{}",
            rules,
            &events[..2 + usize::from(as_of > 12)],
            as_of,
        ));
        let is_harmless = found.iter().any(|finding| finding.starts_with("x@"));
        assert!(!is_harmless, "{as_of}: {found:?}");
    }
    let report = run_in("{}", rules, &events[..2], 14);
    assert!(found(&report).is_empty());
    let pending: Vec<_> = report.pending().iter().map(|one| one.until()).collect();
    assert_eq!(pending, [minute(15)]);
    assert_eq!(found(&run_in("{}", rules, &events[..2], 15)), ["x@15: j"]);
}

#[test]
fn a_count_is_reached_in_the_order_of_the_decisions() {
    let rules = "
rules:
  - id: overload
    events: [{ as: peak, kind: peak }, { as: slow, kind: slow }]
    relate: [{ same: entity, of: [peak, slow] }]
    time: [{ from: peak, to: slow, max: 10m }]
    emit: { kind: overload, entity: peak, at: peak }
  - id: repeated
    events: [{ as: o, kind: overload, count: { gte: 2 }, span: 10m }]
    emit: { kind: repeated, entity: o }
";
    let events = [
        "p1 0 peak a",
        "p2 2 peak b",
        "s2 3 slow b",
        "p3 4 peak c",
        "s3 5 slow c",
        "s1 9 slow a",
    ];
    let repeated = |as_of: i64| -> Vec<Timestamp> {
        let known: Vec<&str> = events
            .into_iter()
            .filter(|line| event(line).at() <= minute(as_of))
            .collect();
        let report = run_in("{}", rules, &known, as_of);
        let created = report.created().iter().map(|one| one.event());
        let repeated = created.filter(|event| event.kind() == "repeated");
        repeated.map(Event::at).collect()
    };
    assert!(repeated(4).is_empty());
    for as_of in [5, 8, 9, 100] {
        assert_eq!(repeated(as_of), [minute(5)], "{as_of}");
    }
}

#[test]
fn a_comparison_with_events_of_an_earlier_time_waits_for_their_decision() {
    let rules = "
rules:
  - id: overload
    events: [{ as: peak, kind: peak }, { as: slow, kind: slow }]
    relate: [{ same: entity, of: [peak, slow] }]
    time: [{ from: peak, to: slow, max: 10m }]
    emit: { kind: overload, entity: peak, at: peak, keep: [v] }
  - id: outlier
    events:
      - as: o
        kind: overload
        value:
          v: { peers: { group: pool, ratio: { gt: 2 }, count: { gte: 1 }, within: 2m } }
    emit: { kind: outlier, entity: o }
";
    let events = [
        "p1 0 peak a v=9",
        "p2 0 peak b v=1",
        "p3 1 peak c v=20",
        "s1 1 slow a",
        "s2 1 slow b",
        "s3 8 slow c",
    ];
    let outliers = |events: &[&str], as_of: i64| -> Vec<String> {
        let mut found = found(&run_in(POOL, rules, events, as_of));
        found.retain(|finding| finding.contains("overload#"));
        found
    };
    assert!(outliers(&events[..5], 11).is_empty());
    assert_eq!(outliers(&events[..5], 12), ["a@12: overload#p1+s1"]);
    assert_eq!(outliers(&events, 100), ["c@13: overload#p3+s3"]);
}

/// Evaluates random events at each time. An event created by an evaluation must also be
/// created with the same id by all later evaluations.
#[test]
fn later_evaluations_keep_the_created_events() {
    let rules = "
rules:
  - id: overload
    events:
      - { as: peak, kind: a }
      - { as: slow, kind: b }
      - { as: rest, kind: c, count: 0 }
    time:
      - { from: peak, to: slow, min: -2m, max: 6m }
      - { from: slow, to: rest, max: 3m }
    emit: { kind: overload, entity: peak, at: peak }
  - id: chain
    events: [{ as: o, kind: overload }, { as: d, kind: d }]
    time: [{ from: d, to: o, min: -4m, max: 5m }]
    emit: { kind: chain, entity: o, at: o }
  - id: outlier
    events:
      - { as: n, kind: d, value: { v: { peers: { group: all, ratio: { gt: 2 }, count: { gte: 1 }, within: 3m } } } }
    emit: { kind: outlier, entity: n, at: n }
  - id: calm
    events:
      - { as: d, kind: d }
      - { as: o, kinds: [chain, outlier], count: 0 }
    time: [{ from: d, to: o, min: -3m, max: 3m }]
    emit: { kind: calm, entity: d }
  - id: loud
    events: [{ as: d, kind: a }, { as: o, kinds: [chain, outlier], count: { gte: 1 } }]
    time: [{ from: d, to: o, min: -9m, max: 9m }]
    emit: { kind: loud, entity: d }
";
    let topology = "{ groups: { all: { g: [x, y, z] } } }";
    let mut seed: u64 = 5;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..40 {
        let lines: Vec<String> = (0..10)
            .map(|i| {
                let kind = ["a", "a", "b", "b", "c", "d", "d"][random(7) as usize];
                let entity = ["x", "y", "z"][random(3) as usize];
                format!("e{i} {} {kind} {entity} v={}", random(30), 1 + random(9))
            })
            .collect();
        let mut earlier: BTreeSet<(String, String, Timestamp)> = BTreeSet::new();
        for as_of in 0..60 {
            let known: Vec<&str> = lines
                .iter()
                .map(String::as_str)
                .filter(|line| event(line).at() <= minute(as_of))
                .collect();
            let report = run_in(topology, rules, &known, as_of);
            let created: BTreeSet<_> = report
                .created()
                .iter()
                .map(|finding| {
                    assert!(finding.decided_at() <= minute(as_of));
                    let event = finding.event();
                    (event.kind().to_owned(), event.id().to_owned(), event.at())
                })
                .collect();
            let lost: Vec<_> = earlier.difference(&created).collect();
            assert!(lost.is_empty(), "{as_of}: {lost:?} in {lines:?}");
            earlier = created;
        }
        for (kind, ..) in earlier {
            *kinds.entry(kind).or_default() += 1;
        }
    }
    assert_eq!(kinds.len(), 5, "{kinds:?}");
}

#[test]
fn overlapping_spans_create_one_result() {
    let rules = "
rules:
  - id: burst
    events: [{ as: f, kind: fail, count: { gte: 3 }, span: 10m }]
    relate: [{ same: entity, of: [f] }]
    emit: { kind: burst, entity: f }
";
    let at = |minutes: &[i64]| {
        let events: Vec<String> = minutes
            .iter()
            .map(|at| format!("e{at} {at} fail x"))
            .collect();
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        run(rules, &events)
    };
    assert_eq!(at(&[0, 5, 10]), ["x@10: e0 e5 e10"]);
    assert!(at(&[0, 5, 11]).is_empty());
    assert_eq!(at(&[0, 5, 10, 15, 20]), ["x@10: e0 e5 e10 e15 e20"]);
    assert_eq!(
        at(&[0, 1, 2, 30, 50, 51, 52]),
        ["x@2: e0 e1 e2", "x@52: e50 e51 e52"]
    );
}

#[test]
fn further_events_do_not_change_the_time_of_a_created_event() {
    let rules = "
rules:
  - id: jams
    events: [{ as: j, kind: jam, count: { gte: 3, distinct: part }, span: 10m }]
    relate: [{ same: entity, of: [j] }]
    emit: { kind: defective, entity: j }
  - id: heat
    events: [{ as: d, kind: defective }, { as: h, kind: hot, count: { gte: 1 } }]
    time: [{ from: d, to: h, max: 30m }]
    cause: d
";
    let events = [
        "j1 0 jam window part=a",
        "j2 2 jam window part=b",
        "j3 3 jam window part=b",
        "j4 4 jam window part=c",
        "h1 8 hot bed",
        "j5 12 jam window part=a",
        "j6 13 jam window part=b",
    ];
    for (last, ids) in [
        (4, "j1 j2 j3 j4"),
        (5, "j1 j2 j3 j4"),
        (6, "j1 j2 j3 j4 j5"),
        (7, "j1 j2 j3 j4 j5 j6"),
    ] {
        let report = run_in("{}", rules, &events[..last], 60);
        assert_eq!(found(&report), [format!("window@4: {ids}")]);
        let expected: &[&str] = if last == 4 {
            &[""]
        } else {
            &["jams#j1: h1", ""]
        };
        assert_eq!(incidents(&report), expected);
    }
}

#[test]
fn a_count_with_a_comparison_is_reached_after_the_comparison() {
    let rules = "
rules:
  - id: high
    events:
      - as: x
        kind: load
        count: { gte: 2 }
        span: 10m
        value: { load: { peers: { group: pool, ratio: { gte: 3 }, count: { gte: 2 }, within: 2m } } }
    relate: [{ same: entity, of: [x] }]
    emit: { kind: overloaded, entity: x }
";
    let events = [
        "x1 0 load a load=9",
        "b1 0 load b load=1",
        "c1 0 load c load=1",
        "x2 1 load a load=9",
        "x3 5 load a load=9",
        "b2 5 load b load=1",
        "c2 5 load c load=1",
    ];
    assert_eq!(found(&run_in(POOL, rules, &events, 60)), ["a@3: x1 x2 x3"]);
}

#[test]
fn a_single_event_creates_one_result_for_its_group() {
    let rules = "
rules:
  - id: after-start
    events:
      - { as: a, kind: start }
      - { as: b, kind: fail, count: { gte: 2 }, span: 5m }
    time: [{ from: a, to: b, max: 1h }]
    emit: { kind: unstable, entity: a }
";
    let events = [
        "s 0 start x",
        "e1 1 fail x",
        "e2 2 fail y",
        "e3 20 fail x",
        "e4 40 fail x",
        "e5 41 fail x",
        "e6 61 fail x",
        "e7 62 fail x",
    ];
    assert_eq!(run(rules, &events), ["x@2: s e1 e2 e4 e5"]);
}

#[test]
fn each_single_event_creates_one_result_for_equal_groups() {
    let rules = "
rules:
  - id: repeated
    events: [{ as: x, kind: restart }, { as: y, kind: restart, count: { gte: 1 } }]
    relate: [{ same: entity, of: [x, y] }]
    time: [{ from: x, to: y, min: -10m, max: 10m }]
    emit: { kind: repeated, entity: x }
";
    let events = ["a 0 restart s", "b 5 restart s", "c 12 restart s"];
    assert_eq!(run(rules, &events[..2]), ["s@5: a b", "s@5: b a"]);
    assert_eq!(run(rules, &events), ["s@5: a b", "s@5: b a c", "s@12: c b"]);

    let undecided = "
rules:
  - id: repeated
    events:
      - { as: x, kind: restart }
      - { as: y, kind: restart, count: { gte: 1 } }
      - { as: z, kind: stop, count: 0 }
    relate: [{ same: entity, of: [x, y, z] }]
    time: [{ from: x, to: y, min: -10m, max: 10m }, { from: x, to: z, max: 20m }]
    emit: { kind: repeated, entity: x }
";
    let report = run_in("{}", undecided, &events[..2], 5);
    assert_eq!(pending(&report), ["repeated@20: a b", "repeated@25: b a"]);
}

#[test]
fn equal_single_events_create_one_result_with_their_group() {
    let rules = "
rules:
  - id: pair
    events:
      - { as: a, kind: x }
      - { as: b, kind: x }
      - { as: c, kind: x, count: { gte: 1 } }
    relate: [{ same: entity, of: [a, b, c] }]
    time: [{ from: a, to: b, min: -9m, max: 9m }, { from: a, to: c, min: -9m, max: 9m }]
    emit: { kind: pair, entity: a }
";
    let events = ["1 0 x s", "2 1 x s", "3 2 x s"];
    assert_eq!(
        run(rules, &events),
        ["s@2: 1 2 3", "s@2: 1 3 2", "s@2: 2 3 1"]
    );
}

#[test]
fn a_record_of_several_kinds_counts_once() {
    let rules = "
rules:
  - id: twice
    events: [{ as: e, tag: alarm, count: { gte: 2 }, span: 10m }]
    emit: { kind: twice, entity: e }
  - id: pair
    events: [{ as: a, kind: first }, { as: b, kind: second }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: pair, entity: a }
";
    let one = ["e1 0 first x #alarm @r1", "e2 0 second x #alarm @r1"];
    assert!(run(rules, &one).is_empty());
    let two = ["e1 0 first x #alarm @r1", "e2 0 second x #alarm @r2"];
    assert_eq!(run(rules, &two), ["x@0: e1 e2", "x@0: e1 e2"]);
}

#[test]
fn different_values_are_counted() {
    let rules = "
rules:
  - id: stages
    events:
      - { as: e, tags: [enter, spread, leave], count: { gte: 2, distinct: tag }, span: 1h }
    relate: [{ same: entity, of: [e] }]
    emit: { kind: several_stages, entity: e }
  - id: users
    events: [{ as: e, kind: login, count: { gte: 2, distinct: user }, span: 1h }]
    relate: [{ same: entity, of: [e] }]
    emit: { kind: several_users, entity: e }
";
    assert!(run(rules, &["e1 0 a x #enter #alarm", "e2 1 b x #enter"]).is_empty());
    assert_eq!(
        run(rules, &["e1 0 a x #enter #alarm", "e2 1 b x #leave"]),
        ["x@1: e1 e2"]
    );
    let logins = [
        "l1 0 login x user=ann",
        "l2 1 login x user=ann",
        "l3 2 login x",
        "l4 3 login x user=bob",
    ];
    assert!(run(rules, &logins[..3]).is_empty());
    assert_eq!(run(rules, &logins), ["x@3: l1 l2 l4"]);
}

#[test]
fn events_of_a_relation_share_one_value() {
    let rules = |count: u32| {
        format!(
            "
rules:
  - id: together
    events: [{{ as: a, kind: start }}, {{ as: b, kind: next, count: {{ gte: {count} }} }}]
    relate: [{{ same: tag, of: [a, b] }}]
    time: [{{ from: a, to: b, max: 1h }}]
    emit: {{ kind: together, entity: a }}
"
        )
    };
    let events = ["a 0 start x #p #q", "b1 1 next x #p", "b2 2 next x #q"];
    assert!(run(&rules(2), &events).is_empty());
    assert_eq!(run(&rules(1), &events), ["x@1: a b1", "x@2: a b2"]);
}

#[test]
fn an_event_in_any_shared_group_is_not_absent() {
    let topology = "
groups:
  area: { north: [x, y], south: [x, z] }
";
    let rules = "
rules:
  - id: alone
    events: [{ as: a, kind: stop }, { as: b, kind: notice, count: 0 }]
    relate: [{ same: { group: area }, of: [a, b] }]
    time: [{ from: b, to: a, max: 1h }]
    emit: { kind: unannounced, entity: a }
";
    let run = |events: &[&str]| found(&run_in(topology, rules, events, 10_000));
    assert!(run(&["a 60 stop x", "b 30 notice z"]).is_empty());
    assert_eq!(run(&["a 60 stop y", "b 30 notice z"]), ["y@60: a"]);
    assert!(run(&["a 60 stop unknown"]).is_empty());
}

#[test]
fn values_are_equal_only_with_the_same_type() {
    let rules = "
rules:
  - id: same
    events: [{ as: a, kind: first }, { as: b, kind: second }]
    relate: [{ same: order, of: [a, b] }]
    time: [{ from: a, to: b, max: 1h }]
    emit: { kind: same, entity: b, keep: [order, amount, note] }
";
    assert!(run(rules, &["a 0 first x", "b 1 second x"]).is_empty());
    assert!(run(rules, &["a 0 first x order=1", "b 1 second x order=one"]).is_empty());
    let events = [
        "a 0 first x order=7 amount=5 note=old",
        "b 1 second y order=7 amount=3",
    ];
    let report = run_in("{}", rules, &events, 60);
    assert_eq!(found(&report), ["y@1: a b"]);
    let first = rules.replace("entity: b", "entity: a");
    let kept = run_in("{}", &first, &events, 60);
    let kept = kept.created()[0].event();
    assert_eq!(
        kept.value("amount"),
        Number::new(5.0).map(Into::into).as_ref()
    );
    let kept = report.created()[0].event();
    assert_eq!(
        kept.value("amount"),
        Number::new(3.0).map(Into::into).as_ref()
    );
    assert_eq!(kept.value("note"), Some(&"old".into()));
    assert_eq!(kept.values().len(), 3);
}

#[test]
fn a_pair_of_equal_kinds_is_found_once() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: down }, { as: b, kind: down }]
    relate: [{ linked: beside, from: a, to: b, hops: 2 }]
    time: [{ from: a, to: b, min: -5m, max: 5m }]
    emit: { kind: pair, entity: b }
";
    let topology =
        "{ undirected: [beside], links: [[x, beside, m], [m, beside, y], [y, beside, z]] }";
    let report = run_in(topology, rules, &["d1 0 down x", "d2 5 down y"], 60);
    assert_eq!(found(&report), ["y@5: d1 d2", "x@5: d2 d1"]);
    assert!(
        found(&run_in(
            topology,
            rules,
            &["d1 0 down x", "d2 5 down z"],
            60
        ))
        .is_empty()
    );
    assert!(
        found(&run_in(
            topology,
            rules,
            &["d1 0 down x", "d2 6 down y"],
            60
        ))
        .is_empty()
    );

    let same = rules.replace(
        "{ linked: beside, from: a, to: b, hops: 2 }",
        "{ same: entity, of: [a, b] }",
    );
    let report = run_in("{}", &same, &["d1 0 down x", "d2 5 down x"], 60);
    assert_eq!(found(&report), ["x@5: d1 d2"]);
}

#[test]
fn links_are_followed_in_their_direction() {
    let topology = "links: [[web, uses, db]]";
    let rules = "
rules:
  - id: slow
    events: [{ as: a, kind: peak }, { as: b, kind: slow, count: { gte: 1 } }]
    relate: [{ linked: uses, from: b, to: a }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: slowed, entity: a }
";
    let events = [
        "p1 0 peak db",
        "s1 1 slow web",
        "p2 0 peak web",
        "s2 1 slow db",
    ];
    assert_eq!(
        found(&run_in(topology, rules, &events, 60)),
        ["db@1: p1 s1"]
    );
}

#[test]
fn three_single_events_follow_each_other() {
    let rules = "
rules:
  - id: chain
    events: [{ as: c, kind: third }, { as: a, kind: first }, { as: b, kind: second }]
    relate: [{ same: user, of: [a, b, c] }]
    time:
      - { from: a, to: b, max: 10m }
      - { from: b, to: c, min: 1m, max: 10m }
    emit: { kind: chain, entity: c }
";
    let events = [
        "a1 0 first x user=ann",
        "a2 1 first x user=bob",
        "b1 5 second y user=ann",
        "c0 5 third z user=ann",
        "c1 6 third z user=ann",
        "c2 6 third z user=bob",
        "c3 16 third z user=ann",
    ];
    assert_eq!(run(rules, &events), ["z@6: a1 b1 c1"]);
}

#[test]
fn numeric_bounds_are_exact() {
    let rules = |bounds: &str| {
        format!(
            "
rules:
  - id: hot
    events: [{{ as: t, kind: temperature, value: {{ celsius: {bounds} }} }}]
    emit: {{ kind: hot, entity: t }}
"
        )
    };
    let events = [
        "t1 1 temperature a celsius=79",
        "t2 2 temperature b celsius=80",
        "t3 3 temperature c celsius=90",
        "t4 4 temperature d celsius=high",
        "t5 5 temperature e",
    ];
    for (bounds, expected) in [
        ("{ gte: 80 }", ["b@2: t2", "c@3: t3"].as_slice()),
        ("{ gt: 80 }", &["c@3: t3"]),
        ("{ lte: 80 }", &["a@1: t1", "b@2: t2"]),
        ("{ lt: 80 }", &["a@1: t1"]),
        ("{ gt: 79, lt: 90 }", &["b@2: t2"]),
    ] {
        assert_eq!(run(&rules(bounds), &events), expected, "{bounds}");
    }
}

#[test]
fn ignored_values_do_not_match() {
    let rules = |ignore: &str| {
        format!(
            "
ignore: [{ignore}]
rules:
  - id: repeated
    events: [{{ as: f, kind: fail, count: {{ gte: 2 }}, span: 10m }}]
    relate: [{{ same: account, of: [f] }}]
    emit: {{ kind: repeated, entity: f }}
"
        )
    };
    let events = [
        "e1 1 fail x account=ann",
        "e2 2 fail x account=ann",
        "e3 3 fail y account=robot",
        "e4 4 fail z account=robot",
        "e5 5 fail z account=robot",
    ];
    let (ann, robot) = ("x@2: e1 e2", "z@4: e3 e4 e5");
    let run = |ignore: &str| run_in("{}", &rules(ignore), &events, 60);
    assert_eq!(found(&run("")), [ann, robot]);

    let listed = run("{ same: account, values: [robot, 7] }");
    assert_eq!(found(&listed), [ann]);
    assert!(listed.ignored().is_empty());

    assert_eq!(found(&run("{ same: account, above: 3 }")), [ann, robot]);
    let above = run("{ same: account, above: 2 }");
    assert_eq!(found(&above), [ann]);
    let [ignored] = above.ignored() else {
        panic!("{:?}", above.ignored());
    };
    assert_eq!(ignored.field().to_string(), "value `account`");
    assert_eq!(ignored.value(), &"robot".into());
    assert_eq!(ignored.events(), 3);
}

#[test]
fn created_ids_do_not_repeat_input_ids() {
    let rules = "
rules:
  - id: seen
    events: [{ as: a, kind: first }]
    emit: { kind: second, entity: a }
  - id: seen-again
    events: [{ as: b, kind: second }]
    emit: { kind: third, entity: b }
";
    let report = run_in("{}", rules, &["seen#e2 0 first x", "e2 1 first y"], 60);
    let ids: Vec<&str> = report
        .created()
        .iter()
        .map(|one| one.event().id())
        .collect();
    let again = ["seen-again#seen#seen#e2", "seen-again#seen#e2~2"];
    assert_eq!(ids[..2], ["seen#seen#e2", "seen#e2~2"]);
    assert_eq!(ids[2..], again);
    let last: Vec<&str> = report.findings().map(|one| one.event().id()).collect();
    assert_eq!(last, again);
    assert_eq!(found(&report)[2..], ["x@0: seen#seen#e2", "y@1: seen#e2~2"]);
}

#[test]
fn an_id_contains_the_events_that_identify_the_result() {
    let rule = |entries: &str, relate: &str, time: &str| {
        format!(
            "
rules:
  - id: r
    events: [{entries}]
    relate: [{relate}]
    time: [{time}]
    emit: {{ kind: found, entity: f }}
"
        )
    };
    let single = "{ as: d, kind: deploy }";
    let counted = "{ as: f, kind: fail, count: { gte: 2 }, span: 10m }";
    let both = format!("{single}, {counted}");
    let absent = "{ as: f, kind: deploy }, { as: n, kind: other, count: 0 }";
    let pair = "{ as: f, kind: fail }, { as: g, kind: fail }";
    let events = [
        "d1 9 deploy x",
        "f1 1 fail x v=1",
        "f2 2 fail y v=1",
        "f3 3 fail x v=2",
        "f4 4 fail y v=2",
    ];
    let same = "{ same: entity, of: [d, f] }";
    let cases: [(&str, &str, &[&str]); 7] = [
        (counted, "", &["r#f1"]),
        (counted, "{ same: entity, of: [f] }", &["r#f1", "r#f2"]),
        (&both, "", &["r#d1"]),
        (&both, same, &["r#d1"]),
        // The single event does not determine the group.
        (&both, "{ same: entity, of: [f] }", &["r#d1+f1", "r#d1+f2"]),
        (absent, "", &["r#d1"]),
        // The entries have the order of the rule.
        (
            pair,
            "{ same: v, of: [f, g] }",
            &["r#f1+f2", "r#f2+f1", "r#f3+f4", "r#f4+f3"],
        ),
    ];
    for (entries, relate, expected) in cases {
        let to = if entries.contains("as: d") {
            "d"
        } else if entries.contains("as: g") {
            "g"
        } else {
            "n"
        };
        let time = format!("{{ from: f, to: {to}, min: -20m, max: 20m }}");
        let time = if entries == counted { "" } else { &time };
        let report = run_in("{}", &rule(entries, relate, time), &events, 60);
        let mut ids: Vec<&str> = report
            .created()
            .iter()
            .map(|one| one.event().id())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, expected, "{entries} {relate}");
    }
}

/// Adds random events in a random order of time. The other results keep their ids.
#[test]
fn a_late_event_does_not_change_other_ids() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    time: [{ from: a, to: b, max: 6m }]
    emit: { kind: pair, entity: a }
  - id: burst
    events: [{ as: c, kind: c, count: { gte: 2 }, span: 4m }]
    relate: [{ same: entity, of: [c] }]
    emit: { kind: burst, entity: c }
  - id: chain
    events: [{ as: p, kind: pair }, { as: u, kind: burst }]
    time: [{ from: p, to: u, min: -9m, max: 9m }]
    emit: { kind: chain, entity: u }
  - id: failure
    events:
      - { as: f, kind: down, silent: allowed }
      - { as: l, kind: b, count: { gte: 1 } }
    relate: [{ cut_off: on, from: f, to: l }]
    time: [{ from: f, to: l, max: 3m }]
    cause: f
";
    let topology =
        "{ undirected: [on], origins: [o], links: [[o, on, x], [x, on, y], [y, on, z]] }";
    let mut seed: u64 = 11;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut compared: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..150 {
        let lines: Vec<String> = (0..14)
            .map(|i| {
                let kind = ["a", "b", "c", "c"][random(4) as usize];
                let entity = ["x", "y", "z"][random(3) as usize];
                format!("e{i} {} {kind} {entity}", random(40))
            })
            .collect();
        let mut earlier: BTreeMap<Vec<String>, String> = BTreeMap::new();
        for known in 1..=lines.len() {
            let known: Vec<&str> = lines[..known].iter().map(String::as_str).collect();
            let report = run_in(topology, rules, &known, 60);
            let created = report.created().iter().map(|finding| {
                let events = finding.events().values().flatten().cloned();
                let key = [finding.rule().to_owned()].into_iter().chain(events);
                (key.collect::<Vec<_>>(), finding.event().id().to_owned())
            });
            let first: BTreeSet<&str> = report
                .incidents()
                .iter()
                .map(|one| one.causes()[0].id())
                .collect();
            assert_eq!(first.len(), report.incidents().len());
            let mut silent: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            for link in report.incidents().iter().flat_map(Incident::links) {
                silent
                    .entry(link.cause())
                    .or_default()
                    .insert(link.effect());
            }
            let silent = silent.into_iter().map(|(cause, effects)| {
                let entity = cause.split('#').next().unwrap();
                let key = ["failure", entity].into_iter().chain(effects);
                (key.map(str::to_owned).collect(), cause.to_owned())
            });
            let results: BTreeMap<Vec<String>, String> = created.chain(silent).collect();
            for (key, id) in &results {
                if let Some(earlier) = earlier.get(key) {
                    assert_eq!(earlier, id, "{known:?}");
                    *compared.entry(key[0].clone()).or_default() += 1;
                }
            }
            earlier = results;
        }
    }
    assert!(
        compared.len() == 4 && compared.values().all(|&n| n > 100),
        "{compared:?}"
    );
}

#[test]
fn a_repeated_event_counts_once_and_a_contradicting_one_is_an_error() {
    let rules = RuleSet::from_yaml(
        "
rules:
  - id: twice
    events: [{ as: e, kind: fail, count: { gte: 2 }, span: 10m }]
    emit: { kind: twice, entity: e }
",
    )
    .unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let run = |events: &[&str]| correlator.run(events.iter().map(|line| event(line)), minute(60));
    let report = run(&["e1 0 fail x", "e1 0 fail x"]).unwrap();
    assert!(report.created().is_empty());

    let errors = run(&["e1 0 fail x", "e1 1 fail x", "e2 0 fail y", "e1 2 fail x"]).unwrap_err();
    assert_eq!(errors.as_slice(), [EventError::DuplicateId("e1".into())]);
    let nameless = Event::new("e3", "fail", " ", minute(0));
    let errors = correlator.run([nameless], minute(60)).unwrap_err();
    assert_eq!(errors.as_slice(), [EventError::EmptyEntity("e3".into())]);
}

#[test]
fn invalid_events_are_excluded_on_request() {
    let rules = RuleSet::from_yaml(
        "
rules:
  - id: unanswered
    events: [{ as: a, kind: ask }, { as: r, kind: reply, count: 0 }]
    relate: [{ same: entity, of: [a, r] }]
    time: [{ from: a, to: r, max: 5m }]
    emit: { kind: unanswered, entity: a }
",
    )
    .unwrap();
    let strict = Correlator::new(rules, Topology::default()).unwrap();
    let lenient = strict.clone().skip_invalid_events();
    let valid = [
        event("a1 0 ask x"),
        event("a2 0 ask y"),
        event("r2 1 reply y"),
        event("a3 0 ask z"),
        event("a3 0 ask z"),
    ];
    let invalid = [
        event("d1 1 ask v"),
        event("d1 2 ask v"),
        event("d1 1 ask v"),
        event("r1 1 reply x"),
        Event::new("r1", "reply", "", minute(1)),
        Event::new("k1", " ", "", minute(1)),
        Event::new("", "ask", "w", minute(1)),
        Event::new("", "ask", "w", minute(2)),
        Event::new(" ", "reply", "w", minute(1)),
    ];
    let expected = [
        EventError::EmptyId {
            kind: "ask".into(),
            entity: "w".into(),
        },
        EventError::EmptyId {
            kind: "reply".into(),
            entity: "w".into(),
        },
        EventError::EmptyKind("k1".into()),
        EventError::EmptyEntity("k1".into()),
        EventError::EmptyEntity("r1".into()),
        EventError::DuplicateId("d1".into()),
        EventError::DuplicateId("r1".into()),
    ];
    let clean = strict.run(valid.clone(), minute(60)).unwrap();
    assert!(clean.invalid_events().is_empty());
    let ids: Vec<&str> = clean.created().iter().map(|one| one.event().id()).collect();
    assert_eq!(ids, ["unanswered#a1", "unanswered#a3"]);

    let mut all: Vec<Event> = valid.into_iter().chain(invalid).collect();
    for _ in 0..all.len() {
        all.rotate_left(1);
        let errors = strict.run(all.clone(), minute(60)).unwrap_err();
        assert_eq!(errors.as_slice(), expected);
        let report = lenient.run(all.clone(), minute(60)).unwrap();
        assert_eq!(report.invalid_events(), expected);
        assert_eq!(report.created(), clean.created());
        assert_eq!(report.unexplained(), clean.unexplained());
        let explainer = lenient.explainer(all.clone(), minute(60)).unwrap();
        assert_eq!(explainer.invalid_events(), expected);
    }
}

#[test]
fn rejects_a_topology_without_the_required_kinds() {
    let rules = RuleSet::from_yaml(
        "
rules:
  - id: slow
    events: [{ as: a, kind: peak }, { as: b, kind: slow }]
    relate: [{ linked: uses, from: b, to: a }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: slowed, entity: a }
",
    )
    .unwrap();
    assert!(Correlator::new(rules, Topology::default()).is_err());
}

/// Returns each incident as `selected (others): events`, followed by the
/// unexplained events.
fn incidents(report: &Report) -> Vec<String> {
    let ids = |causes: &[Cause]| -> Vec<String> {
        causes.iter().map(|cause| cause.id().to_owned()).collect()
    };
    let incident = |incident: &Incident| {
        let selected = incident.selected();
        let others = &incident.causes()[selected.len()..];
        let mut line = ids(selected).join(" = ");
        if !others.is_empty() {
            line += &format!(" ({})", ids(others).join(" "));
        }
        format!("{line}: {}", incident.events().join(" "))
    };
    let mut lines: Vec<String> = report.incidents().iter().map(incident).collect();
    lines.push(report.unexplained().join(" "));
    lines
}

const CAUSES: &str = "
context: [notice]
rules:
  - id: x
    events: [{ as: c, kind: x }, { as: e, kinds: [e, y, z], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
  - id: y
    events: [{ as: c, kind: y }, { as: e, kinds: [e, x], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
  - id: pair
    events: [{ as: z, kind: z, count: { gte: 2 }, span: 10m }]
    relate: [{ same: entity, of: [z] }]
    emit: { kind: pair, entity: z }
  - id: after-pair
    events: [{ as: c, kind: pair }, { as: e, kind: w, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
  - id: before-pair
    events: [{ as: c, kind: v }, { as: e, kind: pair }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
";

#[test]
fn the_cause_with_the_most_events_is_selected() {
    let cases: [(&[&str], &[&str]); 10] = [
        (
            &["x1 0 x a", "e1 1 e a", "e2 2 e a", "y1 8 y b", "e3 9 e a"],
            &["x1: e1 e2 e3", "y1"],
        ),
        (
            &["x1 0 x a", "x2 3 x a", "e1 1 e a", "e2 9 e a", "e3 12 e a"],
            &["x1 = x2: e1 e2 e3", ""],
        ),
        (
            &[
                "x1 0 x a",
                "x2 5 x a",
                "e1 1 e a",
                "e2 2 e a",
                "e3 9 e a",
                "e4 15 e a",
            ],
            &["x1 (x2): e1 e2 e3", "x2: e4", ""],
        ),
        (
            &["x1 0 x a", "x2 5 x a", "e1 1 e a", "e2 9 e a"],
            &["x1 (x2): e1 e2", ""],
        ),
        (
            &["x1 0 x a", "x2 0 x b", "e1 1 e a", "e2 1 e b"],
            &["x1: e1", "x2: e2", ""],
        ),
        // The effect of an effect belongs to the first cause.
        (
            &[
                "x1 0 x a",
                "y1 9 y a",
                "e1 13 e a",
                "n1 0 notice a",
                "o1 0 other a",
            ],
            &["x1: y1 e1", "o1"],
        ),
        // Two events that explain each other are tied.
        (&["x1 0 x a", "y1 0 y a"], &["x1 = y1: x1 y1", ""]),
        // All events of `pair` are explained, so its effect is explained.
        (
            &["x1 0 x a", "z1 1 z a", "z2 9 z a", "w1 15 w a"],
            &["x1: z1 z2 w1", ""],
        ),
        // One event of `pair` is not explained, so `pair` remains a cause.
        (
            &["x1 0 x a", "z1 9 z a", "z2 12 z a", "w1 15 w a"],
            &["x1: z1", "pair#z1: w1", ""],
        ),
        // An explained `pair` explains its events.
        (
            &["v1 5 v a", "z1 1 z a", "z2 9 z a", "w1 15 w a"],
            &["v1: z1 z2 w1", ""],
        ),
    ];
    for (events, expected) in cases {
        assert_eq!(incidents(&run_in("{}", CAUSES, events, 60)), expected);
    }
}

const PREFER_LARGEST: &str = "
rules:
  - id: x
    events: [{ as: c, kind: x }, { as: e, kinds: [e, f], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: size
  - id: y
    events: [{ as: c, kinds: [y, h] }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: size
  - id: weight
    events: [{ as: c, kind: w }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: weight
  - id: without
    events: [{ as: c, kinds: [v, u] }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
  - id: also-with
    events: [{ as: c, kind: v }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: size
  - id: mutual
    events: [{ as: c, kind: m }, { as: e, kinds: [m, e], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, min: -10m, max: 10m }]
    cause: c
    prefer_largest: size
  - id: pair
    events: [{ as: p, kind: p, count: { gte: 2 }, span: 10m }]
    relate: [{ same: entity, of: [p] }]
    emit: { kind: pair, entity: p, keep: [size] }
  - id: after-pair
    events: [{ as: c, kind: pair }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: size
  - id: copied
    events: [{ as: h, kind: h }]
    emit: { kind: copy, entity: h, keep: [size] }
  - id: after-copy
    events: [{ as: c, kind: copy }, { as: e, kinds: [h, e], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: size
";

#[test]
fn the_largest_value_decides_between_equal_causes() {
    let cases: [(&[&str], &[&str], Option<&str>); 18] = [
        (
            &["x1 0 x a size=2", "y1 1 y a size=45", "e1 4 e a"],
            &["y1 (x1): e1", ""],
            Some("size x1=2 y1=45"),
        ),
        (
            &["x1 0 x a size=-1", "x2 1 x a size=-2.5", "e1 4 e a"],
            &["x1 (x2): e1", ""],
            Some("size x1=-1 x2=-2.5"),
        ),
        // The number of explained events is compared first.
        (
            &["x1 0 x a size=2", "x2 5 x a size=9", "e1 4 e a", "e2 6 e a"],
            &["x1 (x2): e1 e2", ""],
            None,
        ),
        // The remaining event of the other cause forms a separate incident.
        (
            &[
                "x1 0 x a size=9",
                "x2 5 x a size=2",
                "e1 4 e a",
                "e2 6 e a",
                "e3 12 e a",
            ],
            &["x1 (x2): e1 e2", "x2: e3", ""],
            Some("size x1=9 x2=2"),
        ),
        // Causes with the same largest value remain tied.
        (
            &[
                "x1 0 x a size=5",
                "x2 1 x a size=5",
                "x3 2 x a size=1",
                "e1 4 e a",
            ],
            &["x1 = x2 (x3): e1", ""],
            Some("size x1=5 x2=5 x3=1"),
        ),
        (
            &["x1 0 x a size=5", "x2 1 x a size=5", "e1 4 e a"],
            &["x1 = x2: e1", ""],
            None,
        ),
        // The created event has the value of the event that it was created from.
        (
            &["h1 0 h a size=9", "x1 1 x a size=2", "e1 4 e a", "f1 5 f a"],
            &["h1 = copied#h1 (x1): h1 e1", "x1: f1", ""],
            Some("size copied#h1=9 h1=9 x1=2"),
        ),
        // The third cause has no event in common with the first one.
        (
            &[
                "x1 0 x a size=5",
                "x2 8 x a size=1",
                "x3 16 x a size=5",
                "e1 4 e a",
                "e2 9 e a",
                "e3 17 e a",
                "e4 22 e a",
            ],
            &["x1 (x2): e1 e2", "x3 (x2): e3 e4", ""],
            Some("size x1=5 x2=1 x3=5"),
        ),
        // No value, or a text.
        (
            &["x1 0 x a size=2", "x2 1 x a", "e1 4 e a"],
            &["x1 = x2: e1", ""],
            None,
        ),
        (
            &["x1 0 x a size=2", "x2 1 x a size=large", "e1 4 e a"],
            &["x1 = x2: e1", ""],
            None,
        ),
        // Rules with different values, and rules without the key.
        (
            &["x1 0 x a size=2", "w1 1 w a size=3 weight=4", "e1 4 e a"],
            &["w1 = x1: e1", ""],
            None,
        ),
        (
            &["x1 0 x a size=2", "u1 1 u a size=3", "e1 4 e a"],
            &["u1 = x1: e1", ""],
            None,
        ),
        (
            &["x1 0 x a size=2", "v1 1 v a size=3", "e1 4 e a"],
            &["v1 = x1: e1", ""],
            None,
        ),
        // A single cause is not compared.
        (
            &["x1 0 x a size=2", "e1 4 e a", "y1 0 y b size=3", "e2 4 e b"],
            &["x1: e1", "y1: e2", ""],
            None,
        ),
        // Two events that explain each other.
        (
            &["m1 0 m a size=2", "m2 1 m a size=3", "e1 4 e a"],
            &["m2 (m1): m1 e1", ""],
            Some("size m1=2 m2=3"),
        ),
        (
            &["m1 0 m a size=2", "m2 1 m a size=3"],
            &["m2 (m1): m1", ""],
            Some("size m1=2 m2=3"),
        ),
        // The value of a created event.
        (
            &[
                "x1 0 x a size=2",
                "p1 0 p a size=1",
                "p2 1 p a size=7",
                "e1 4 e a",
            ],
            &["pair#p1 (x1): e1", ""],
            Some("size pair#p1=7 x1=2"),
        ),
        (
            &[
                "x1 0 x a size=8",
                "p1 0 p a size=1",
                "p2 1 p a size=7",
                "e1 4 e a",
            ],
            &["x1 (pair#p1): e1", ""],
            Some("size pair#p1=7 x1=8"),
        ),
    ];
    for (events, expected, compared) in cases {
        let report = run_in("{}", PREFER_LARGEST, events, 60);
        assert_eq!(incidents(&report), expected, "{events:?}");
        let preference = report.incidents()[0].prefer_largest().map(|preference| {
            let causes = preference.causes().iter();
            let causes = causes.map(|(id, number)| format!(" {id}={}", number.get()));
            preference.value().to_owned() + &causes.collect::<String>()
        });
        assert_eq!(preference.as_deref(), compared, "{events:?}");
        let reversed: Vec<&str> = events.iter().rev().copied().collect();
        assert_eq!(run_in("{}", PREFER_LARGEST, &reversed, 60), report);
    }
}

#[test]
fn a_cause_without_an_event_remains_tied() {
    let rules = "
rules:
  - id: cut
    events: [{ as: f, kind: fault, silent: allowed }, { as: d, kind: down, count: { gte: 1 } }]
    relate: [{ cut_off: wire, from: f, to: d }]
    time: [{ from: f, to: d, max: 5m }]
    cause: f
    prefer_largest: size
";
    let topology =
        "{ undirected: [wire], origins: [root], links: [[root, wire, hub], [hub, wire, a]] }";
    let report = run_in(topology, rules, &["d1 0 down a"], 60);
    assert_eq!(report.incidents()[0].selected().len(), 2);
    let events = [
        "f1 0 fault hub size=1",
        "f2 0 fault a size=2",
        "d1 1 down a",
    ];
    let report = run_in(topology, rules, &events, 60);
    assert_eq!(incidents(&report), ["f2 (f1): d1", ""]);
}

#[test]
fn a_preferred_value_only_affects_ties() {
    let without = PREFER_LARGEST.replace("    prefer_largest: size\n", "");
    let without = without.replace("    prefer_largest: weight\n", "");
    let mut seed: u64 = 11;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let explained = |report: &Report| -> BTreeSet<String> {
        let incidents = report.incidents().iter();
        let ids = incidents.flat_map(|incident| {
            let causes = incident.causes().iter().map(|cause| cause.id().to_owned());
            causes.chain(incident.events().iter().cloned())
        });
        ids.collect()
    };
    let (mut same, mut resolved) = (0, 0);
    for _ in 0..300 {
        let events: Vec<String> = (0..3 + random(8))
            .map(|i| {
                let kind = ["x", "y", "w", "m", "p", "h", "e", "e", "e", "f"][random(10) as usize];
                let (at, size) = (random(20), random(4));
                format!("{kind}{i} {at} {kind} a size={size} weight={size}")
            })
            .collect();
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        let report = run_in("{}", PREFER_LARGEST, &events, 60);
        let before = run_in("{}", &without, &events, 60);
        assert_eq!(explained(&report), explained(&before), "{events:?}");
        assert_eq!(report.unexplained(), before.unexplained(), "{events:?}");
        let mut of_incidents: Vec<&String> = Vec::new();
        for incident in report.incidents() {
            of_incidents.extend(incident.events());
        }
        let distinct: BTreeSet<&String> = of_incidents.iter().copied().collect();
        assert_eq!(distinct.len(), of_incidents.len(), "{events:?}");
        if before.incidents().iter().any(Incident::is_tied) {
            let mut incidents = report.incidents().iter();
            resolved += usize::from(incidents.any(|one| one.prefer_largest().is_some()));
        } else {
            assert_eq!(incidents(&report), incidents(&before), "{events:?}");
            same += 1;
        }
    }
    assert!(same > 50 && resolved > 50, "{same} {resolved}");
}

const WEIGHTS: &str = "
weights:
  - { kinds: [x, e, pair, m], value: size }
  - { kind: f, weight: 2.5 }
  - { kind: g, weight: 0 }
rules:
  - id: x
    events: [{ as: c, kinds: [x, y] }, { as: e, kinds: [e, f, g, n], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
    prefer_largest: rank
  - id: mutual
    events: [{ as: c, kind: m }, { as: e, kinds: [m, e], count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, min: -10m, max: 10m }]
    cause: c
  - id: pair
    events: [{ as: p, kind: p, count: { gte: 2 }, span: 10m }]
    relate: [{ same: entity, of: [p] }]
    emit: { kind: pair, entity: p, keep: [size] }
  - id: after-pair
    events: [{ as: c, kind: pair }, { as: e, kind: e, count: { gte: 1 } }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
  - id: pair-after
    events: [{ as: c, kind: x }, { as: e, kind: pair }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
";

/// The weights of the causes of each incident.
fn weights(report: &Report) -> Vec<String> {
    let incidents = report.incidents().iter();
    let lines = incidents.map(|incident| {
        let causes = incident.causes().iter();
        let causes = causes.map(|cause| {
            let weight = cause.weight().unwrap().get();
            format!("{}={weight}", cause.id())
        });
        assert_eq!(incident.weight(), incident.selected()[0].weight());
        causes.collect::<Vec<_>>().join(" ")
    });
    lines.collect()
}

#[test]
fn the_largest_weight_selects_the_cause_and_the_first_incident() {
    let cases: [(&[&str], &[&str], &[&str]); 15] = [
        // One large effect outweighs several small ones.
        (
            &[
                "x1 0 x a size=1",
                "e1 1 e a size=1",
                "e2 2 e a size=1",
                "x2 9 x a size=1",
                "e3 9 e a size=1",
                "e4 19 e a size=1023",
            ],
            &["x2 (x1): e3 e4", "x1: e1 e2", ""],
            &["x2=12 x1=2", "x1=3"],
        ),
        // The event of the cause is included.
        (
            &["x1 0 x a size=7", "x2 1 x a size=3", "e1 2 e a size=1"],
            &["x1 (x2): e1", ""],
            &["x1=4 x2=3"],
        ),
        // The later incident has the larger weight. Incidents with the same weight are sorted by
        // time.
        (
            &[
                "x1 0 x a size=1",
                "e1 1 e a size=1",
                "x2 5 x b size=1",
                "e2 6 e b size=3",
                "x3 3 x c size=1",
                "e3 4 e c size=1",
            ],
            &["x2: e2", "x1: e1", "x3: e3", ""],
            &["x2=3", "x1=2", "x3=2"],
        ),
        // The time of an incident is the time of its first event, which can precede the cause.
        (
            &[
                "e1 0 e a size=1",
                "m2 5 m a size=1",
                "m1 2 m b size=1",
                "e2 3 e b size=1",
            ],
            &["m2: e1", "m1: e2", ""],
            &["m2=2", "m1=2"],
        ),
        // The other causes are sorted by weight.
        (
            &[
                "x1 0 x a size=1",
                "x2 9 x a size=1",
                "e1 9 e a size=1",
                "e2 10 e a size=1",
                "x3 12 x a size=1",
                "e3 19 e a size=1023",
            ],
            &["x2 (x3 x1): e1 e2 e3", ""],
            &["x2=13 x3=11 x1=3"],
        ),
        // No definition, no value, a text and a negative number.
        (
            &["y1 0 y a size=1023", "n1 1 n a size=1023"],
            &["y1: n1", ""],
            &["y1=2"],
        ),
        (
            &["x1 0 x a", "e1 1 e a size=large", "e2 2 e a size=-8"],
            &["x1: e1 e2", ""],
            &["x1=2"],
        ),
        // Fixed weights. An event with the weight 0 is still explained.
        (
            &["x1 0 x a size=0", "f1 1 f a", "f2 2 f a"],
            &["x1: f1 f2", ""],
            &["x1=5"],
        ),
        (&["x1 0 x a size=0", "g1 1 g a"], &["x1: g1", ""], &["x1=0"]),
        // A cause without a remaining event is not selected for its own weight.
        (
            &["x1 0 x a size=1023", "x2 1 x a size=1", "e1 2 e a size=1"],
            &["x1 (x2): e1", ""],
            &["x1=11 x2=2"],
        ),
        // `prefer_largest` decides between causes with the same weight.
        (
            &[
                "x1 0 x a size=1 rank=4",
                "x2 1 x a size=1 rank=9",
                "e1 2 e a size=1",
            ],
            &["x2 (x1): e1", ""],
            &["x2=2 x1=2"],
        ),
        (
            &["x1 0 x a size=1", "x2 1 x a size=1", "e1 2 e a size=1"],
            &["x1 = x2: e1", ""],
            &["x1=2 x2=2"],
        ),
        // Two events that explain each other are counted once.
        (
            &["m1 0 m a size=1", "m2 1 m a size=3", "e1 4 e a size=1"],
            &["m1 = m2: m1 m2 e1", ""],
            &["m1=4 m2=4"],
        ),
        // A created event is counted as a cause.
        (
            &["p1 0 p a size=1", "p2 1 p a size=7", "e1 4 e a size=1"],
            &["pair#p1: e1", ""],
            &["pair#p1=4"],
        ),
        // The events from which it was created are counted as effects.
        (
            &["x1 0 x a size=1", "p1 1 p a size=1", "p2 2 p a size=7"],
            &["x1: p1 p2", ""],
            &["x1=3"],
        ),
    ];
    for (events, expected, weight) in cases {
        let report = run_in("{}", WEIGHTS, events, 60);
        assert_eq!(incidents(&report), expected, "{events:?}");
        assert_eq!(weights(&report), weight, "{events:?}");
        let reversed: Vec<&str> = events.iter().rev().copied().collect();
        assert_eq!(run_in("{}", WEIGHTS, &reversed, 60), report);
    }
}

#[test]
fn a_cause_without_an_event_has_the_weight_of_its_effects() {
    let rules = "
weights: [{ kinds: [fault, down], value: size }]
rules:
  - id: cut
    events: [{ as: f, kind: fault, silent: allowed }, { as: d, kind: down, count: { gte: 1 } }]
    relate: [{ cut_off: wire, from: f, to: d }]
    time: [{ from: f, to: d, max: 5m }]
    cause: f
";
    let topology =
        "{ undirected: [wire], origins: [root], links: [[root, wire, hub], [hub, wire, a]] }";
    let report = run_in(topology, rules, &["d1 0 down a size=3"], 60);
    assert_eq!(weights(&report), ["fault@a#d1=2 fault@hub#d1=2"]);
    let events = ["f1 0 fault a size=0", "d1 1 down a size=3"];
    let report = run_in(topology, rules, &events, 60);
    assert_eq!(incidents(&report), ["f1 (fault@hub#d1): d1", ""]);
    assert_eq!(weights(&report), ["f1=2 fault@hub#d1=2"]);
}

#[test]
fn weights_do_not_change_which_events_are_explained() {
    let (_, rules) = WEIGHTS.split_once("rules:").unwrap();
    let without = format!("rules:{rules}");
    let mut seed: u64 = 5;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let explained = |report: &Report| -> BTreeSet<String> {
        let incidents = report.incidents().iter();
        incidents.flat_map(|one| one.events().to_vec()).collect()
    };
    let mut different = 0;
    for _ in 0..300 {
        let mut sizes = BTreeMap::new();
        let events: Vec<String> = (0..4 + random(9))
            .map(|i| {
                let kind = ["x", "x", "y", "m", "p", "e", "e", "e", "f", "g"][random(10) as usize];
                let (at, size) = (random(20), (1_u64 << random(8)) - 1);
                let weight = match kind {
                    "x" | "m" | "e" => size.count_ones() as f64,
                    "f" => 2.5,
                    "g" => 0.0,
                    _ => 1.0,
                };
                sizes.insert(format!("{kind}{i}"), weight);
                format!("{kind}{i} {at} {kind} a size={size}")
            })
            .collect();
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        let report = run_in("{}", WEIGHTS, &events, 60);
        let before = run_in("{}", &without, &events, 60);
        assert!(before.incidents().iter().all(|one| one.weight().is_none()));
        assert_eq!(explained(&report), explained(&before), "{events:?}");
        assert_eq!(report.unexplained(), before.unexplained(), "{events:?}");
        let number: usize = report
            .incidents()
            .iter()
            .map(|one| one.events().len())
            .sum();
        assert_eq!(number, explained(&report).len(), "{events:?}");
        let mut last = f64::INFINITY;
        for incident in report.incidents() {
            let weight = incident.weight().unwrap().get();
            assert!(weight <= last, "{events:?}");
            last = weight;
            for cause in incident.causes() {
                let own = sizes
                    .get(cause.id())
                    .filter(|_| !cause.events().iter().any(|event| event == cause.id()));
                let of = cause.events().iter().map(|event| sizes[event]);
                let expected = of.sum::<f64>() + own.copied().unwrap_or_default();
                let found = cause.weight().unwrap().get();
                assert!(found <= weight, "{events:?}");
                if !cause.id().starts_with("pair") {
                    assert!((found - expected).abs() < 1e-9, "{events:?} {}", cause.id());
                }
            }
        }
        different += usize::from(incidents(&report) != incidents(&before));
    }
    assert!(different > 100, "{different}");
}

#[test]
fn a_cause_does_not_explain_itself_over_a_created_event() {
    let rules = "
rules:
  - id: spreads
    events: [{ as: c, kind: first }, { as: e, kind: next }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
  - id: both
    events: [{ as: c, kind: first }, { as: e, kind: next }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    emit: { kind: both, entity: c }
  - id: after-both
    events: [{ as: c, kind: both }, { as: e, kind: last }]
    relate: [{ same: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 10m }]
    cause: c
";
    let events = ["f1 0 first a", "n1 1 next a", "e1 2 last a"];
    assert_eq!(
        incidents(&run_in("{}", rules, &events, 60)),
        ["f1: n1 e1", ""]
    );
}

#[test]
fn every_link_belongs_to_an_incident() {
    let events = [
        "x1 0 x a",
        "e1 1 e a",
        "e2 2 e a",
        "v1 5 v a",
        "z1 9 z a",
        "x2 12 x a",
        "z2 13 z a",
        "e3 14 e a",
        "e4 15 e a",
    ];
    let report = run_in("{}", CAUSES, &events, 60);
    let expected = ["x1 (v1): e1 e2 z1", "x2 (v1): z2 e3 e4", ""];
    assert_eq!(incidents(&report), expected);
    let links = report.incidents()[1].links();
    assert!(
        links
            .iter()
            .any(|link| (link.cause(), link.effect()) == ("v1", "pair#z1"))
    );
}

const NETWORK: &str = "
undirected: [on]
origins: [o]
links: [[o, on, a], [o, on, b], [b, on, c], [c, on, d], [a, on, e], [b, on, e], [app, uses, d]]
";

/// A rule with a `silent` cause, the given relation and the given time limit.
fn silent(relate: &str, time: &str) -> String {
    format!(
        "
rules:
  - id: silent
    events:
      - {{ as: c, kind: down, silent: allowed }}
      - {{ as: e, kind: lost, count: {{ gte: 1 }} }}
    relate: [{{ {relate} }}]
    time: [{{ {time} }}]
    cause: c
"
    )
}

#[test]
fn an_entity_without_an_event_can_be_a_cause() {
    let cut_off = silent(
        "cut_off: on, from: c, to: e",
        "from: c, to: e, min: -1m, max: 10m",
    );
    let uses = silent("linked: uses, from: e, to: c", "from: c, to: e, max: 10m");
    let later = silent(
        "linked: uses, from: e, to: c",
        "from: c, to: e, min: 5m, max: 10m",
    );
    let before = silent(
        "linked: uses, from: e, to: c",
        "from: e, to: c, min: -10m, max: 0m",
    );
    let hops = silent(
        "linked: on, from: c, to: e, hops: 2",
        "from: c, to: e, max: 10m",
    );
    let cases: [(&str, &[&str], &[&str]); 13] = [
        (
            &cut_off,
            &["l1 0 lost c", "l2 1 lost d"],
            &["down@b#l1 = down@c#l1 (down@d#l2): l1 l2", ""],
        ),
        // The topology does not contain `x`.
        (&cut_off, &["c1 0 down x", "l1 1 lost x"], &["c1 l1"]),
        // `e` has a second path, so only its own failure explains the event.
        (&cut_off, &["l1 0 lost e"], &["down@e#l1: l1", ""]),
        // The range of possible times is 11 minutes.
        (
            &uses,
            &["l1 0 lost app", "l2 10 lost app"],
            &["down@d#l1: l1 l2", ""],
        ),
        (
            &uses,
            &["l1 0 lost app", "l2 11 lost app"],
            &["down@d#l1: l1", "down@d#l2: l2", ""],
        ),
        (
            &later,
            &["l1 0 lost app", "l2 5 lost app"],
            &["down@d#l1: l1 l2", ""],
        ),
        (
            &later,
            &["l1 0 lost app", "l2 6 lost app"],
            &["down@d#l1: l1", "down@d#l2: l2", ""],
        ),
        (
            &before,
            &["l1 0 lost app", "l2 10 lost app"],
            &["down@d#l1: l1 l2", ""],
        ),
        // The third event starts a separate cause, which does not explain the second.
        (
            &uses,
            &["l1 0 lost app", "l2 10 lost app", "l3 20 lost app"],
            &["down@d#l1: l1 l2", "down@d#l3: l3", ""],
        ),
        // The event of `d` explains the first event, not the second.
        (
            &uses,
            &["c1 0 down d", "l1 5 lost app", "l2 30 lost app"],
            &["c1: l1", "down@d#l2: l2", ""],
        ),
        // A cause with an event ranks higher than a cause without an event.
        (
            &cut_off,
            &["c1 0 down c", "l1 1 lost d"],
            &["c1 (down@b#l1 down@d#l1): l1", ""],
        ),
        // The origin is not a cause. `e` is linked to `o` over two links.
        (&hops, &["l1 0 lost d"], &["down@b#l1 = down@c#l1: l1", ""]),
        (
            &uses,
            &["down@d#l1 0 other d", "l1 5 lost app"],
            &["down@d#l1~2: l1", "down@d#l1"],
        ),
    ];
    for (rules, events, expected) in cases {
        let report = run_in(NETWORK, rules, events, 60);
        assert_eq!(incidents(&report), expected, "{rules}");
    }
    let report = run_in(NETWORK, &uses, &["l1 5 lost app"], 60);
    let cause = &report.incidents()[0].causes()[0];
    assert!(cause.is_silent());
    assert_eq!(
        (cause.kind(), cause.entity(), cause.at()),
        ("down", "d", None)
    );
}

#[test]
fn a_cause_without_an_event_satisfies_all_conditions() {
    let rules = "
rules:
  - id: several
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: lost, count: { gte: 2 } }
      - { as: s, kind: slow }
      - { as: planned, kind: work, count: 0 }
    relate:
      - { cut_off: on, from: c, to: e }
      - { linked: on, from: c, to: s }
      - { same: entity, of: [c, planned] }
    time:
      - { from: c, to: e, max: 10m }
      - { from: c, to: s, max: 5m }
      - { from: planned, to: c, max: 1h }
    cause: c
";
    let events = ["l1 100 lost c", "l2 101 lost d", "s1 99 slow e"];
    let expected = ["down@b#s1: s1 l1 l2", ""];
    assert_eq!(incidents(&run_in(NETWORK, rules, &events, 200)), expected);
    for (added, unexplained) in [("w1 80 work b", "w1 s1 l1 l2"), ("w1 80 work c", "w1")] {
        let report = run_in(NETWORK, rules, &[&events[..], &[added]].concat(), 200);
        assert_eq!(report.unexplained().join(" "), unexplained);
    }
    let one_missing = ["l1 100 lost c", "s1 99 slow e"];
    assert_eq!(
        incidents(&run_in(NETWORK, rules, &one_missing, 200)),
        ["s1 l1"]
    );
}

#[test]
fn rules_share_a_cause_without_an_event() {
    let first = silent("cut_off: on, from: c, to: e", "from: c, to: e, max: 10m");
    let second = "
  - id: neighbor
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: slow, count: { gte: 1 } }
    relate: [{ linked: on, from: c, to: e }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
";
    let rules = first + second;
    // Both events have the common cause times 0 to 1.
    let report = run_in(NETWORK, &rules, &["l1 10 lost c", "s1 1 slow e"], 60);
    let expected = ["down@b#s1 (down@a#s1 down@c#l1): s1 l1", ""];
    assert_eq!(incidents(&report), expected);
    let links: Vec<_> = report.incidents()[0].links().iter().collect();
    assert_eq!((links[1].cause(), links[1].effect()), ("down@b#s1", "s1"));
    assert_eq!((links[1].rule(), links[1].version()), ("neighbor", 1));

    let report = run_in(NETWORK, &rules, &["l1 12 lost c", "s1 1 slow e"], 60);
    let expected = ["down@a#s1 = down@b#s1: s1", "down@b#l1 = down@c#l1: l1", ""];
    assert_eq!(incidents(&report), expected);
}

#[test]
fn the_first_event_of_all_rules_identifies_a_cause_without_an_event() {
    let first = silent("linked: uses, from: e, to: c", "from: c, to: e, max: 10m");
    let second = "
  - id: before
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: slow, count: { gte: 1 } }
    relate: [{ linked: uses, from: e, to: c }]
    time: [{ from: e, to: c, max: 10m }]
    cause: c
";
    // The common cause times are 2 to 5. The match of `l1` has the earlier latest time.
    let events = ["l1 5 lost app", "s1 2 slow app"];
    let report = run_in(NETWORK, &(first + second), &events, 60);
    assert_eq!(incidents(&report), ["down@d#s1: s1 l1", ""]);
}

#[test]
fn all_events_that_reach_the_count_determine_the_time_of_a_silent_cause() {
    let rules = "
rules:
  - id: bursts
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: lost, count: { gte: 2 }, span: 2m }
    relate: [{ linked: uses, from: e, to: c }]
    time: [{ from: c, to: e, max: 20m }]
    cause: c
  - id: neighbor
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: slow, count: { gte: 1 } }
    relate: [{ linked: uses, from: e, to: c }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
";
    // The failure occurs at 0 at the latest, but `s1` requires 5 to 10.
    let events = [
        "l1 0 lost app",
        "l2 1 lost app",
        "s1 10 slow app",
        "l3 15 lost app",
        "l4 16 lost app",
    ];
    let expected = ["down@d#l1: l1 l2 l3 l4", "down@d#s1: s1", ""];
    assert_eq!(incidents(&run_in(NETWORK, rules, &events, 60)), expected);
}

const REFUNDS: &str = "
rules:
  - id: large
    events: [{ as: r, kind: refund, sum: { amount: { gte: 10 } }, span: 5m }]
    relate: [{ same: user, of: [r] }]
    emit: { kind: spike, entity: r }
";

#[test]
fn a_sum_is_reached_within_the_span() {
    let events = [
        "r1 0 refund s user=a amount=6",
        "r2 5 refund s user=a amount=4",
        "r3 6 refund s user=a amount=5",
        "r4 0 refund s user=b amount=9",
        "r5 6 refund s user=b amount=9",
        "r6 1 refund s user=a",
        "r7 1 refund s user=a amount=many",
    ];
    assert_eq!(run(REFUNDS, &events), ["s@5: r1 r2"]);
    let lower = REFUNDS.replace("gte: 10", "gte: 9");
    let expected = ["s@0: r4", "s@5: r1 r2 r3", "s@6: r5"];
    let mut found = run(&lower, &events);
    found.sort();
    assert_eq!(found, expected);
}

#[test]
fn a_number_of_one_record_is_added_once() {
    let events = |last: &str| {
        let last = format!("r2 1 refund t user=a amount={last}");
        run(REFUNDS, &["r1 0 refund s user=a amount=6 @x", &last])
    };
    assert_eq!(events("6 @x"), [""; 0]);
    assert_eq!(events("5 @x"), ["t@1: r1 r2"]);
    assert_eq!(events("6 @y"), ["t@1: r1 r2"]);
}

#[test]
fn decimal_numbers_reach_their_decimal_sum() {
    let rules = REFUNDS.replace("gte: 10", "gte: 0.8");
    let events = [
        "r1 0 refund s user=a amount=0.7",
        "r2 1 refund s user=a amount=0.1",
    ];
    assert_eq!(run(&rules, &events), ["s@1: r1 r2"]);
    let rules = REFUNDS.replace("gte: 10", "gte: 0.80000001");
    assert_eq!(run(&rules, &events), [""; 0]);
}

#[test]
fn a_sum_without_a_span_includes_all_events_within_the_time_limits() {
    let rules = "
rules:
  - id: outage-costs
    events:
      - { as: o, kind: outage }
      - { as: f, kind: failed, count: { gte: 2 }, sum: { amount: { gte: 10 } } }
    relate: [{ same: entity, of: [o, f] }]
    time: [{ from: o, to: f, max: 60m }]
    cause: o
";
    let causes = |events: &[&str]| run_in("{}", rules, events, 100).incidents().len();
    let (outage, first) = ("o 0 outage s", "f1 1 failed s amount=-5");
    assert_eq!(causes(&[outage, first, "f2 50 failed s amount=10"]), 0);
    assert_eq!(causes(&[outage, first, "f2 50 failed s amount=15"]), 1);
    assert_eq!(causes(&[outage, "f2 50 failed s amount=15"]), 0);
    let later = ["f2 50 failed s amount=5", "f3 51 failed s amount=6"];
    assert_eq!(causes(&[outage, first, later[0], later[1]]), 0);
    assert_eq!(causes(&[outage, first, "f2 61 failed s amount=15"]), 0);
}

/// Compares the result with a direct calculation for each time span.
#[test]
fn sums_agree_with_a_direct_calculation() {
    let mut seed: u64 = 5;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let mut reached = 0;
    for _ in 0..300 {
        let mut events: Vec<(i64, i64, i64)> = (0..10)
            .map(|_| (random(20), random(9) - 2, random(3)))
            .collect();
        events.sort_unstable();
        let mut runs: Vec<(usize, usize, i64)> = Vec::new();
        for (start, &(first, ..)) in events.iter().enumerate() {
            let end = events.partition_point(|&(at, ..)| at <= first + 5);
            let is_reached_at = |time: i64| {
                let mut numbers: Vec<(i64, i64)> = Vec::new();
                for (i, &(at, amount, source)) in events[..end].iter().enumerate().skip(start) {
                    let record = if source == 0 { -1 } else { i as i64 };
                    if at <= time && !numbers.contains(&(record, amount)) {
                        numbers.push((record, amount));
                    }
                }
                numbers.iter().map(|(_, amount)| amount).sum::<i64>() >= 10
            };
            if !is_reached_at(first + 5) {
                continue;
            }
            let reached = (first..=first + 5)
                .rev()
                .take_while(|&time| is_reached_at(time))
                .last();
            match runs.last_mut() {
                Some(last) if start < last.1 => last.1 = end,
                _ => runs.push((start, end, reached.expect("the end of the span"))),
            }
        }
        let expected: Vec<String> = runs
            .iter()
            .map(|&(start, end, reached)| {
                let ids: Vec<String> = (start..end).map(|i| format!("r{i}")).collect();
                format!("s@{reached}: {}", ids.join(" "))
            })
            .collect();
        reached += expected.len();
        let lines: Vec<String> = events
            .iter()
            .enumerate()
            .map(|(i, (at, amount, source))| {
                let source = if *source == 0 { " @one" } else { "" };
                format!("r{i} {at} refund s user=a amount={amount}{source}")
            })
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(run(REFUNDS, &lines), expected, "{lines:?}");
    }
    assert!(reached > 200, "{reached}");
}

const POOL: &str = "groups: { pool: { p: [a, b, c, d], q: [d, e] } }";

/// Returns the findings of a rule for `load` events of kind `load`.
fn outliers(limit: &str, events: &[&str], as_of: i64) -> Vec<String> {
    let rules = format!(
        "
rules:
  - id: r
    events: [{{ as: x, kind: load, value: {{ load: {limit} }} }}]
    emit: {{ kind: outlier, entity: x }}
"
    );
    found(&run_in(POOL, &rules, events, as_of))
}

fn peers(ratio: &str) -> String {
    format!("{{ peers: {{ group: pool, ratio: {{ {ratio} }}, count: {{ gte: 2 }}, within: 2m }} }}")
}

#[test]
fn a_value_is_compared_only_with_events_with_the_tags_of_the_entry() {
    let rules = "
rules:
  - id: r
    events:
      - as: x
        kind: load
        tags: [day, night]
        value: { load: { peers: { group: pool, ratio: { gte: 3 }, count: { gte: 2 }, within: 2m } } }
    emit: { kind: outlier, entity: x }
";
    let events = |tag: &str| {
        let events = [
            "1 5 load a #day load=6".to_owned(),
            "2 5 load b #night load=1".to_owned(),
            format!("3 5 load c {tag} load=2"),
        ];
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        found(&run_in(POOL, rules, &events, 60))
    };
    assert_eq!(events("#day"), ["a@7: 1"]);
    assert!(events("#test").is_empty());
}

#[test]
fn a_value_is_compared_with_the_median_of_its_group() {
    let high = &peers("gte: 3");
    for (what, limit, events, expected) in [
        (
            "equal to three times the median of 0.1 and 0.3",
            high,
            vec![
                "1 5 load a load=0.6",
                "2 5 load b load=0.1",
                "3 5 load c load=0.3",
            ],
            vec!["a@7: 1"],
        ),
        (
            "less than three times the median",
            high,
            vec![
                "1 5 load a load=5.9",
                "2 5 load b load=1",
                "3 5 load c load=3",
            ],
            vec![],
        ),
        (
            "equal to an excluded bound",
            &peers("gt: 3"),
            vec![
                "1 5 load a load=0.6",
                "2 5 load b load=0.1",
                "3 5 load c load=0.3",
            ],
            vec![],
        ),
        (
            "half of the median",
            &peers("lte: 0.5"),
            vec![
                "1 5 load a load=2",
                "2 5 load b load=4",
                "3 5 load c load=4",
            ],
            vec!["a@7: 1"],
        ),
        (
            "a single other member",
            high,
            vec!["1 5 load a load=9", "2 5 load b load=1"],
            vec![],
        ),
        (
            "the own values and other groups do not count",
            high,
            vec![
                "1 5 load a load=9",
                "2 5 load b load=1",
                "4 4 load a load=1",
                "5 5 load e load=1",
            ],
            vec![],
        ),
        (
            "members of several groups",
            high,
            vec![
                "1 5 load d load=9",
                "2 5 load b load=1",
                "3 5 load e load=1",
            ],
            vec!["d@7: 1"],
        ),
        (
            "values at both ends of the time",
            high,
            vec![
                "1 5 load a load=9",
                "2 3 load b load=1",
                "3 7 load c load=1",
            ],
            vec!["a@7: 1"],
        ),
        (
            "a value after the end of the time",
            high,
            vec![
                "1 5 load a load=9",
                "2 3 load b load=1",
                "3 8 load c load=1",
            ],
            vec![],
        ),
        (
            "the closest values represent the members",
            high,
            vec![
                "1 5 load a load=9",
                "2 3 load b load=8",
                "3 6 load b load=1",
                "4 4 load c load=1",
                "5 7 load c load=8",
            ],
            vec!["a@7: 1"],
        ),
        (
            "of equally close values, the earlier one is used",
            high,
            vec![
                "1 5 load a load=9",
                "2 4 load b load=1",
                "3 6 load b load=8",
                "4 5 load c load=1",
            ],
            vec!["a@7: 1"],
        ),
        (
            "texts and events of other kinds do not count",
            high,
            vec![
                "1 5 load a load=9",
                "2 5 load b load=1",
                "3 5 load c load=x",
                "4 5 other d load=1",
            ],
            vec![],
        ),
        (
            "a median of zero",
            high,
            vec![
                "1 5 load a load=9",
                "2 5 load b load=0",
                "3 5 load c load=0",
            ],
            vec!["a@7: 1"],
        ),
        (
            "a median of zero has no ratio below a bound",
            &peers("gte: 3, lt: 5"),
            vec![
                "1 5 load a load=9",
                "2 5 load b load=0",
                "3 5 load c load=0",
            ],
            vec![],
        ),
        (
            "a negative median",
            high,
            vec![
                "1 5 load a load=9",
                "2 5 load b load=-1",
                "3 5 load c load=-1",
            ],
            vec![],
        ),
        (
            "an entity without a group",
            high,
            vec![
                "1 5 load z load=9",
                "2 5 load b load=1",
                "3 5 load c load=1",
            ],
            vec![],
        ),
    ] {
        assert_eq!(outliers(limit, &events, 60), expected, "{what}");
    }
}

#[test]
fn a_comparison_with_a_group_is_decided_after_its_time() {
    let events = [
        "1 5 load a load=9",
        "2 5 load b load=1",
        "3 5 load c load=1",
    ];
    assert!(outliers(&peers("gte: 3"), &events, 6).is_empty());
    assert_eq!(outliers(&peers("gte: 3"), &events, 7), ["a@7: 1"]);

    let rules = "
rules:
  - id: r
    events:
      - { as: s, kind: started }
      - as: x
        kind: load
        value: { load: { peers: { group: pool, ratio: { gte: 3 }, count: { gte: 2 }, within: 2m } } }
        count: 0
    time: [{ from: s, to: x, max: 5m }]
    emit: { kind: stable, entity: s }
";
    let started = [
        "0 1 started s",
        "1 5 load a load=9",
        "2 5 load b load=8",
        "3 5 load c load=1",
    ];
    let run = |as_of| found(&run_in(POOL, rules, &started, as_of));
    assert!(run(7).is_empty());
    assert_eq!(run(8), ["s@8: 0"]);
    let above = [
        "0 1 started s",
        "1 5 load a load=9",
        "2 5 load b load=2",
        "3 5 load c load=1",
    ];
    assert!(found(&run_in(POOL, rules, &above, 60)).is_empty());
}

#[test]
fn members_are_compared_by_events_with_the_same_tag() {
    let rules = "
rules:
  - id: r
    events:
      - as: x
        tag: disk
        value: { used: { peers: { group: pool, ratio: { gte: 3 }, count: { gte: 2 }, within: 1m } } }
    emit: { kind: outlier, entity: x }
";
    let events = |tag: &str| {
        let last = format!("3 5 usage c used=1 {tag}");
        let events = [
            "1 5 usage a used=9 #disk",
            "2 5 usage b used=1 #disk",
            &last,
        ];
        found(&run_in(POOL, rules, &events, 60))
    };
    assert_eq!(events("#disk"), ["a@6: 1"]);
    assert!(events("#memory").is_empty());
}

/// Compares the result with a direct calculation over all events.
#[test]
fn comparisons_with_a_group_agree_with_a_direct_calculation() {
    let mut seed: u64 = 9;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let groups = [vec!["a", "b", "c", "d"], vec!["d", "e"]];
    let mut selected = 0;
    for _ in 0..300 {
        let events: Vec<(i64, &str, i64)> = (0..10)
            .map(|_| {
                (
                    random(10),
                    ["a", "b", "c", "d", "e"][random(5) as usize],
                    random(12),
                )
            })
            .collect();
        let mut expected = Vec::new();
        for (i, &(at, entity, load)) in events.iter().enumerate() {
            let mut numbers: Vec<i64> = Vec::new();
            for other in ["a", "b", "c", "d", "e"] {
                let is_shared =
                    |group: &Vec<&str>| group.contains(&entity) && group.contains(&other);
                if other == entity || !groups.iter().any(is_shared) {
                    continue;
                }
                let of_other = events.iter().filter(|(_, of, _)| *of == other);
                let near = of_other.filter(|(time, ..)| (time - at).abs() <= 2);
                // `min_by_key` returns the first event with the lowest id.
                if let Some(closest) = near.min_by_key(|(time, ..)| ((time - at).abs(), *time)) {
                    numbers.push(closest.2);
                }
            }
            numbers.sort_unstable();
            let n = numbers.len();
            if n < 2 {
                continue;
            }
            let twice = numbers[(n - 1) / 2] + numbers[n / 2];
            if load > 0 && load * 2 >= 3 * twice {
                expected.push(format!("{entity}@{}: e{i}", at + 2));
            }
        }
        selected += expected.len();
        let lines: Vec<String> = events
            .iter()
            .enumerate()
            .map(|(i, (at, entity, load))| format!("e{i} {at} load {entity} load={load}"))
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let mut result = outliers(&peers("gte: 3"), &lines, 60);
        result.sort_unstable();
        expected.sort_unstable();
        assert_eq!(result, expected, "{lines:?}");
    }
    assert!(selected > 100, "{selected}");
}

/// Each pending match as `rule@minute: ids`.
fn pending(report: &Report) -> Vec<String> {
    let pending = report.pending().iter().map(|pending| {
        let ids: Vec<&str> = pending
            .events()
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        let until = pending.until().as_millis() / 60_000;
        format!("{}@{until}: {}", pending.rule(), ids.join(" "))
    });
    pending.collect()
}

#[test]
fn a_rule_is_pending_until_the_absence_is_decided() {
    let rules = "
rules:
  - id: no-reply
    events: [{ as: ask, kind: ask }, { as: reply, kind: reply, count: 0 }]
    relate: [{ same: entity, of: [ask, reply] }]
    time: [{ from: ask, to: reply, max: 10m }]
    emit: { kind: no_reply, entity: ask }
  - id: ignored
    events: [{ as: n, kind: no_reply }, { as: call, kind: call, count: 0 }]
    time: [{ from: n, to: call, max: 5m }]
    emit: { kind: ignored, entity: n }
";
    let run = |events: &[&str], as_of| {
        let report = run_in("{}", rules, events, as_of);
        (found(&report), pending(&report))
    };
    let none = Vec::<String>::new;
    let list = |all: &[&str]| -> Vec<String> { all.iter().map(ToString::to_string).collect() };
    let asked = ["a1 5 ask x", "a2 3 ask y"];
    let both = list(&["no-reply@13: a2", "no-reply@15: a1"]);
    assert_eq!(run(&asked, 5), (none(), both));
    assert_eq!(
        run(&asked, 13),
        (
            list(&["y@13: a2"]),
            list(&["no-reply@15: a1", "ignored@18: no-reply#a2"])
        )
    );
    assert_eq!(run(&asked, 20).1, none());
    assert_eq!(
        run(&["a1 5 ask x", "r1 6 reply x"], 7),
        (none(), none()),
        "a reply decides the rule"
    );
    let report = run_in("{}", rules, &asked, 13);
    assert_eq!(report.pending()[0].events()["reply"], none());
    assert_eq!(report.unexplained(), ["a1"]);
}

#[test]
fn rules_with_a_cause_and_comparisons_can_be_pending() {
    let rules = "
rules:
  - id: caused
    events:
      - { as: c, kind: peak }
      - { as: e, kind: slow, count: { gte: 1 } }
      - { as: end, kind: ended, count: 0 }
    time: [{ from: c, to: e, max: 5m }, { from: c, to: end, max: 9m }]
    cause: c
";
    let events = ["c1 1 peak x", "e1 2 slow y"];
    let report = run_in("{}", rules, &events, 9);
    assert_eq!(pending(&report), ["caused@10: c1 e1"]);
    assert!(report.incidents().is_empty());
    let report = run_in("{}", rules, &events, 10);
    assert!(pending(&report).is_empty());
    assert_eq!(report.incidents().len(), 1);

    let rules = format!(
        "rules: [{{ id: r, events: [{{ as: x, kind: load, value: {{ load: {} }} }}], emit: {{ kind: o, entity: x }} }}]",
        peers("gte: 3")
    );
    let events = [
        "1 5 load a load=9",
        "2 5 load b load=1",
        "3 5 load c load=1",
    ];
    assert_eq!(pending(&run_in(POOL, &rules, &events, 6)), ["r@7: 1"]);
    assert!(pending(&run_in(POOL, &rules, &events, 7)).is_empty());
    let few = &events[..2];
    assert!(pending(&run_in(POOL, &rules, few, 6)).is_empty());
}

#[test]
fn equal_events_are_pending_once() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: x }, { as: b, kind: x }, { as: c, kind: y, count: 0 }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, min: -5m, max: 5m }, { from: a, to: c, max: 10m }]
    emit: { kind: pair, entity: a }
";
    let events = ["1 0 x s", "2 2 x s"];
    assert_eq!(pending(&run_in("{}", rules, &events, 5)), ["pair@10: 1 2"]);
    let report = run_in("{}", rules, &events, 11);
    assert_eq!(found(&report), ["s@10: 1 2"]);
    assert!(pending(&report).is_empty());
}

/// The pending matches are the additional results of a later evaluation of the same
/// events. A pending match without a result was changed by a later event.
#[test]
fn pending_matches_agree_with_a_later_evaluation() {
    let rules = "
rules:
  - id: r
    events:
      - { as: a, kind: a }
      - { as: b, kind: b, count: { gte: 2 } }
      - { as: c, kind: c, count: 0 }
    relate: [{ same: entity, of: [a, c] }]
    time: [{ from: a, to: b, max: 6m }, { from: a, to: c, min: -1m, max: 8m }]
    emit: { kind: r, entity: a }
";
    let mut seed: u64 = 3;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let (mut confirmed, mut prevented) = (0, 0);
    for _ in 0..500 {
        let events: Vec<(i64, String)> = (0..8)
            .map(|i| {
                let at = random(16);
                let kind = ["a", "b", "b", "c"][random(4) as usize];
                let entity = ["x", "y", "z"][random(3) as usize];
                (at, format!("e{i} {at} {kind} {entity}"))
            })
            .collect();
        let as_of = 4 + random(10);
        let until = |end: i64| -> Vec<&str> {
            let known = events.iter().filter(|(at, _)| *at <= end);
            known.map(|(_, line)| line.as_str()).collect()
        };
        let early = run_in("{}", rules, &until(as_of), as_of);
        let mut expected: Vec<String> = found(&run_in("{}", rules, &until(as_of), 60))
            .into_iter()
            .filter(|one| !found(&early).contains(one))
            .map(|one| format!("r@{}", one.split_once('@').unwrap().1))
            .collect();
        expected.sort_unstable();
        let mut listed = pending(&early);
        listed.sort_unstable();
        assert_eq!(listed, expected, "{events:?} {as_of}");

        let late = found(&run_in("{}", rules, &until(60), 60));
        let late: Vec<&str> = late
            .iter()
            .map(|one| one.split_once('@').unwrap().1)
            .collect();
        for one in &listed {
            if late.contains(&one.split_once('@').unwrap().1) {
                confirmed += 1;
            } else {
                assert!(events.iter().any(|(at, _)| *at > as_of), "{one}");
                prevented += 1;
            }
        }
    }
    assert!(confirmed > 50 && prevented > 20, "{confirmed} {prevented}");
}

#[test]
fn pending_matches_are_sorted_by_time() {
    let rule = |id: &str, max: &str| {
        format!(
            "
  - id: {id}
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b, count: 0 }}]
    time: [{{ from: a, to: b, max: {max} }}]
    emit: {{ kind: {id}, entity: a }}"
        )
    };
    let rules = format!(
        "rules:{}{}{}",
        rule("first", "9m"),
        rule("second", "3m"),
        rule("third", "6m")
    );
    let report = run_in("{}", &rules, &["1 0 a x"], 1);
    assert_eq!(
        pending(&report),
        ["second@3: 1", "third@6: 1", "first@9: 1"]
    );
}

#[test]
fn another_member_of_a_group_is_at_a_different_entity() {
    let topology = "groups: { pool: { one: [a, b, c], two: [c, d] } }";
    let rules = "
rules:
  - id: spread
    events: [{ as: x, kind: slow }, { as: y, kind: slow, count: { gte: 1 } }]
    relate: [{ same: { group: pool }, of: [x, y] }, { different: entity, of: [x, y] }]
    time: [{ from: x, to: y, max: 5m }]
    emit: { kind: spread, entity: x }
  - id: alone
    events: [{ as: x, kind: slow }, { as: y, kind: slow, count: 0 }]
    relate: [{ same: { group: pool }, of: [x, y] }, { different: entity, of: [x, y] }]
    time: [{ from: x, to: y, min: -5m, max: 5m }]
    emit: { kind: alone, entity: x }
";
    let run = |events: &[&str]| found(&run_in(topology, rules, events, 60));
    assert_eq!(run(&["1 0 slow a", "2 1 slow a"]), ["a@5: 1", "a@6: 2"]);
    let events = ["1 0 slow a", "2 1 slow a", "3 2 slow b", "4 3 slow d"];
    assert_eq!(run(&events), ["d@8: 4", "a@2: 1 3", "a@2: 2 3"]);

    let rules = "
rules:
  - id: other-group
    events: [{ as: x, kind: slow }, { as: y, kind: slow }]
    relate: [{ different: { group: pool }, of: [x, y] }]
    time: [{ from: x, to: y, max: 5m }]
    emit: { kind: other_group, entity: x }
";
    let run = |events: &[&str]| found(&run_in(topology, rules, events, 60));
    assert_eq!(run(&["1 0 slow a", "2 1 slow d"]), ["a@1: 1 2"]);
    assert!(run(&["1 0 slow a", "2 1 slow c"]).is_empty(), "group one");
    assert!(run(&["1 0 slow c", "2 1 slow a"]).is_empty(), "group one");
    assert!(run(&["1 0 slow a", "2 1 slow e"]).is_empty(), "no group");
}

#[test]
fn different_values_can_belong_to_one_customer() {
    let rules = "
ignore: [{ same: address, values: [q] }]
rules:
  - id: moved
    events: [{ as: a, kind: login }, { as: b, kind: login }]
    relate: [{ same: customer, of: [a, b] }, { different: address, of: [a, b] }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: moved, entity: b }
  - id: series
    events: [{ as: s, kind: login, count: { gte: 9 }, span: 1m }]
    relate: [{ same: address, of: [s] }]
    emit: { kind: series, entity: s }
";
    let run = |events: &[&str]| run(rules, events);
    let first = "1 0 login s customer=c address=p";
    let moved = ["s@4: 1 2"];
    assert_eq!(run(&[first, "2 4 login s customer=c address=q"]), moved);
    for other in [
        "2 4 login s customer=c address=p",
        "2 4 login s customer=d address=q",
        "2 4 login s customer=c",
    ] {
        assert!(run(&[first, other]).is_empty(), "{other}");
    }
}

#[test]
fn a_cause_without_an_event_can_be_at_a_different_entity() {
    let rules = silent(
        "linked: uses, from: e, to: c }, { different: { group: pool }, of: [c, e]",
        "from: c, to: e, max: 10m",
    );
    let run = |groups: &str| {
        let topology = format!("links: [[x, uses, h]]\ngroups: {{ pool: {{ {groups} }} }}");
        run_in(&topology, &rules, &["l1 1 lost x"], 60)
            .incidents()
            .len()
    };
    assert_eq!(run("one: [x], two: [h]"), 1);
    assert_eq!(run("one: [x, h]"), 0);
    assert_eq!(run("one: [x]"), 0);
}

#[test]
fn a_function_receives_the_events_in_the_order_of_the_relation() {
    let functions = Functions::new()
        .with("exceeds", |events| {
            let sum = |event: &Event| event.value("sum").and_then(|value| value.as_number());
            sum(events[0]) > sum(events[1])
        })
        .with("three", |events| {
            let ids: Vec<&str> = events.iter().map(|event| event.id()).collect();
            ids == ["3", "1", "2"]
        });
    let run = |relation: &str, events: &[&str]| {
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: p, kind: paid }}, {{ as: q, kind: kept }}, {{ as: r, kind: refund }}]
    relate: [{relation}]
    time: [{{ from: p, to: r, max: 1h }}, {{ from: p, to: q, max: 1h }}]
    emit: {{ kind: f, entity: r }}
"
        );
        found(&run_with(functions.clone(), "{}", &rules, events, 100))
    };
    let events = ["1 0 paid a sum=5", "2 1 kept b sum=5", "3 2 refund c sum=8"];
    let match_ = ["c@2: 1 2 3"];
    let none: [&str; 0] = [];
    assert_eq!(run("{ function: exceeds, of: [r, p] }", &events), match_);
    assert_eq!(run("{ function: exceeds, of: [p, r] }", &events), none);
    assert_eq!(run("{ function: exceeds, of: [p, q] }", &events), none);
    assert_eq!(run("{ function: three, of: [r, p, q] }", &events), match_);
    assert_eq!(run("{ function: three, of: [p, q, r] }", &events), none);
}

#[test]
fn a_function_selects_counted_and_absent_events() {
    let functions = Functions::new().with("late", |events| events[0].at() >= minute(10));
    let run = |entry: &str, events: &[&str]| {
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b, {entry} }}]
    relate: [{{ function: late, of: [b] }}]
    time: [{{ from: a, to: b, max: 1h }}]
    emit: {{ kind: f, entity: a }}
"
        );
        let report = run_with(functions.clone(), "{}", &rules, events, 100);
        found(&report)
    };
    let events = ["1 0 a x", "2 5 b x", "3 11 b x", "4 12 b x"];
    let none: [&str; 0] = [];
    assert_eq!(run("count: { gte: 2 }", &events), ["x@12: 1 3 4"]);
    assert_eq!(run("count: { gte: 3 }", &events), none);
    assert_eq!(run("count: 0", &events), none);
    assert_eq!(run("count: 0", &events[..2]), ["x@60: 1"]);

    let alone = "
rules:
  - id: r
    events: [{ as: b, kind: b, count: { gte: 2 }, span: 1h }]
    relate: [{ function: late, of: [b] }]
    emit: { kind: f, entity: b }
";
    let report = run_with(functions, "{}", alone, &events, 100);
    assert_eq!(found(&report), ["x@12: 3 4"]);
}

/// A function that compares a value produces the same report as `same`. `same` also
/// requires the value if no other event occurs, which is a second relation here.
#[test]
fn a_function_agrees_with_the_same_condition() {
    let functions = Functions::new()
        .with("same_v", |events| {
            let first = events[0].value("v");
            first.is_some() && events.iter().all(|event| event.value("v") == first)
        })
        .with("different_v", |events| {
            let values: Vec<_> = events.iter().map(|event| event.value("v")).collect();
            let is_new = |(i, value): (usize, _)| !values[..i].contains(value);
            values.iter().all(Option::is_some) && values.iter().enumerate().all(is_new)
        });
    for (function, relation) in [("same_v", "same"), ("different_v", "different")] {
        agree(
            &functions,
            &["", " v=1", " v=2", " v=x"],
            |of| format!("{{ function: {function}, of: [{}] }}", of.join(", ")),
            |of| format!("{{ {relation}: v, of: [{}] }}", of.join(", ")),
        );
    }
}

/// `value` also requires the number if no other event occurs, which is a second function
/// here.
#[test]
fn a_function_agrees_with_a_comparison_of_values() {
    type Comparison = fn(f64, f64) -> bool;
    let operators: [(&str, Comparison); 4] = [
        ("gt", |first, second| first > second),
        ("gte", |first, second| first >= second),
        ("lt", |first, second| first < second),
        ("lte", |first, second| first <= second),
    ];
    for (key, is_met) in operators {
        let functions = Functions::new().with("ordered", move |events| {
            let numbers = events
                .iter()
                .map(|event| event.value("v").and_then(|value| value.as_number()));
            let numbers: Option<Vec<f64>> = numbers.collect();
            numbers.is_some_and(|numbers| numbers.windows(2).all(|two| is_met(two[0], two[1])))
        });
        agree(
            &functions,
            &["", " v=1", " v=2", " v=2", " v=3", " v=4", " v=x"],
            |of| {
                let first = of[0];
                let all = of.join(", ");
                format!(
                    "{{ function: ordered, of: [{all}] }}, {{ function: ordered, of: [{first}] }}"
                )
            },
            |of| {
                let two = of.windows(2).map(|two| {
                    let (first, second) = (two[0], two[1]);
                    format!("{{ value: v, of: {first}, {key}: {{ value: v, of: {second} }} }}")
                });
                two.collect::<Vec<_>>().join(", ")
            },
        );
    }
}

#[test]
fn a_value_is_compared_with_another_value_of_another_event() {
    let run = |relation: &str, entry: &str, events: &[&str]| {
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b{entry} }}]
    relate: [{relation}]
    time: [{{ from: a, to: b, max: 1h }}]
    emit: {{ kind: f, entity: a }}
"
        );
        found(&run_in("{}", &rules, events, 100))
    };
    let used = "{ value: used, of: b, gte: { value: capacity, of: a } }";
    let events = [
        "1 0 a x capacity=5 used=9",
        "2 1 b y used=4 capacity=1",
        "3 2 b y used=5",
        "4 3 b y used=7",
        "5 4 b y used=text",
        "6 5 b y capacity=1",
    ];
    let none: [&str; 0] = [];
    assert_eq!(run(used, "", &events), ["x@2: 1 3", "x@3: 1 4"]);
    assert_eq!(run(used, "", &events[1..]), none);
    assert_eq!(run(used, ", count: { gte: 2 }", &events), ["x@3: 1 3 4"]);
    assert_eq!(run(used, ", count: { gte: 3 }", &events), none);
    assert_eq!(run(used, ", count: 0", &events), none);
    let below = [events[0], events[1], events[4], events[5]];
    assert_eq!(run(used, ", count: 0", &below), ["x@60: 1"]);
    let without_number = ["1 0 a x capacity=text"];
    assert_eq!(run(used, ", count: 0", &without_number), none);
    let between = format!("{used}, {{ value: used, of: b, lt: {{ value: used, of: a }} }}");
    assert_eq!(run(&between, "", &[events[0], "2 1 b y used=9"]), none);
    assert_eq!(run(&between, "", &events), ["x@2: 1 3", "x@3: 1 4"]);
}

#[test]
fn a_sum_is_compared_with_a_value_of_another_event() {
    let run = |relation: &str, entry: &str, events: &[&str]| {
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: b, kind: bill }}, {{ as: s, kind: shipped, {entry} }}]
    relate: [{{ same: order, of: [b, s] }}, {relation}]
    time: [{{ from: s, to: b, max: 1h }}]
    emit: {{ kind: f, entity: b }}
"
        );
        let mut found = found(&run_in("{}", &rules, events, 100));
        found.sort();
        found
    };
    let events = [
        "1 1 shipped w order=x amount=6",
        "2 2 shipped w order=x amount=4",
        "3 9 bill x order=x amount=10",
        "4 1 shipped w order=y amount=3",
        "5 2 shipped w order=y amount=3",
        "6 9 bill y order=y amount=10",
        "7 9 bill z order=z amount=10",
        "8 1 shipped w order=v amount=8",
        "9 2 shipped w order=v amount=3",
        "10 9 bill v order=v amount=10",
    ];
    let one = "count: { gte: 1 }";
    let sum = |key: &str| format!("{{ sum: amount, of: s, {key}: {{ value: amount, of: b }} }}");
    let [equal, less, greater] = ["x@9: 3 1 2", "y@9: 6 4 5", "v@9: 10 8 9"];
    assert_eq!(run(&sum("lt"), one, &events), [less]);
    assert_eq!(run(&sum("lte"), one, &events), [equal, less]);
    assert_eq!(run(&sum("gt"), one, &events), [greater]);
    assert_eq!(run(&sum("gte"), one, &events), [greater, equal]);
    let none: [&str; 0] = [];
    assert_eq!(run(&sum("lt"), "count: { gte: 3 }", &events), none);
    let both = format!("{}, {}", sum("lte"), sum("gte"));
    assert_eq!(run(&both, one, &events), [equal]);
    let minimum = "sum: { amount: { gte: 7 } }";
    assert_eq!(run(&sum("lte"), minimum, &events), [equal]);
    let other = "{ sum: pieces, of: s, gt: { value: ordered, of: b } }";
    let pieces = [
        "1 1 shipped w order=x pieces=2 amount=1",
        "2 2 shipped w order=x pieces=2",
        "3 9 bill x order=x ordered=3 pieces=9",
    ];
    assert_eq!(run(other, one, &pieces), ["x@9: 3 1 2"]);
    let both = [
        "1 1 shipped w order=x pieces=2 amount=6",
        "2 2 shipped w order=x pieces=1 amount=4",
        "3 9 bill x order=x amount=5",
    ];
    let minimum = "sum: { pieces: { gte: 3 } }";
    assert_eq!(run(&sum("gt"), minimum, &both), ["x@9: 3 1 2"]);
    assert_eq!(run(&sum("lt"), minimum, &both), none);
}

#[test]
fn the_comparison_of_a_sum_waits_for_later_events() {
    let rules = |option: &str| {
        format!(
            "
rules:
  - id: underpaid
    events: [{{ as: i, kind: invoice }}, {{ as: p, kind: paid, count: {{ gte: 1 }} }}]
    relate:
      - {{ same: entity, of: [i, p] }}
      - {{ sum: amount, of: p, lt: {{ value: amount, of: i }} }}
    time: [{{ from: i, to: p, max: 30m }}]
    emit: {{ kind: underpaid, entity: i }}{option}
  - id: overpaid
    events: [{{ as: i, kind: invoice }}, {{ as: p, kind: paid, count: {{ gte: 1 }} }}]
    relate:
      - {{ same: entity, of: [i, p] }}
      - {{ sum: amount, of: p, gt: {{ value: amount, of: i }} }}
    time: [{{ from: i, to: p, max: 30m }}]
    emit: {{ kind: overpaid, entity: i }}{option}
"
        )
    };
    let all = [
        "i 0 invoice a amount=10",
        "1 5 paid a amount=6",
        "2 20 paid a amount=4",
        "3 30 paid a amount=3",
        "4 31 paid a amount=50",
    ];
    let pending = |report: &Report| -> Vec<(String, i64)> {
        let pending = report.pending().iter();
        let minutes = |at: Timestamp| at.as_millis() / 60_000;
        pending
            .map(|one| (one.rule().to_owned(), minutes(one.until())))
            .collect()
    };
    for (given, as_of, waiting) in [
        (2, 10, Some("underpaid")),
        (3, 20, None),
        (4, 30, None),
        (3, 29, None),
    ] {
        let report = run_in("{}", &rules(""), &all[..given], as_of);
        let expected: Vec<String> = match given {
            4 => vec!["a@30: i 1 2 3".to_owned()],
            _ => Vec::new(),
        };
        assert_eq!(found(&report), expected, "{as_of}");
        let waiting: Vec<(String, i64)> = waiting.iter().map(|one| ((*one).into(), 30)).collect();
        assert_eq!(pending(&report), waiting, "{as_of}");
    }
    let report = run_in("{}", &rules(""), &all, 60);
    assert_eq!(found(&report), ["a@30: i 1 2 3"]);
    assert_eq!(report.created()[0].rule(), "overpaid");

    let report = run_in("{}", &rules("\n    provisional: true"), &all[..2], 10);
    assert!(report.created().is_empty());
    let provisional = &report.provisional()[0];
    assert_eq!(
        (provisional.rule(), provisional.until()),
        ("underpaid", minute(30))
    );
}

#[test]
fn a_compared_sum_contains_each_record_once_and_has_no_rounding_errors() {
    let run = |key: &str, limit: &str, amounts: &[&str]| {
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: b, kind: bill }}, {{ as: s, kind: shipped, count: {{ gte: 1 }} }}]
    relate: [{{ sum: amount, of: s, {key}: {{ value: amount, of: b }} }}]
    time: [{{ from: s, to: b, max: 1h }}]
    emit: {{ kind: f, entity: b }}
"
        );
        let mut events = vec![format!("b 9 bill x amount={limit}")];
        events.extend(
            amounts
                .iter()
                .enumerate()
                .map(|(i, amount)| format!("{i} {i} shipped w {amount}")),
        );
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        found(&run_in("{}", &rules, &events, 100)).join("; ")
    };
    for (limit, amounts) in [
        ("0.3", vec!["amount=0.1", "amount=0.2"]),
        ("0.8", vec!["amount=0.7", "amount=0.1"]),
        ("1", vec!["amount=0.1"; 10]),
        ("-0.3", vec!["amount=-0.1", "amount=-0.2"]),
        ("0.1", vec!["amount=1.1", "amount=-1"]),
        ("0", vec!["amount=0"]),
    ] {
        for (key, is_met) in [("gt", false), ("lt", false), ("gte", true), ("lte", true)] {
            let found = run(key, limit, &amounts);
            assert_eq!(!found.is_empty(), is_met, "{key} {limit}");
        }
    }
    assert_eq!(
        run("gt", "0.29", &["amount=0.1", "amount=0.2"]),
        "x@9: b 0 1"
    );
    let copies = [
        "amount=5 @one",
        "amount=5 @one",
        "amount=5 @two",
        "amount=6 @two",
    ];
    assert_eq!(run("gte", "16", &copies), "x@9: b 0 1 2 3");
    assert_eq!(run("gt", "16", &copies), "");
    let other = ["amount=5", "amount=text", ""];
    assert_eq!(run("lt", "6", &other), "x@9: b 0");
    assert_eq!(run("lt", "text", &other), "");
    assert_eq!(run("lt", "6", &other[1..]), "");
}

/// Returns whether `value` and, with the first number in two parts, `sum` match.
fn exceeds(key: &str, tolerance: &str, first: [&str; 3], second: &str) -> [bool; 2] {
    let rules = format!(
        "
rules:
  - id: one
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b }}]
    relate: [{{ value: v, of: a, {key}: {{ value: w, of: b }}, {tolerance} }}]
    time: [{{ from: a, to: b, max: 1h }}]
    emit: {{ kind: f, entity: a }}
  - id: all
    events: [{{ as: p, kind: p, count: {{ gte: 1 }} }}, {{ as: b, kind: b }}]
    relate: [{{ sum: v, of: p, {key}: {{ value: w, of: b }}, {tolerance} }}]
    time: [{{ from: p, to: b, max: 1h }}]
    emit: {{ kind: f, entity: b }}
"
    );
    let [whole, part, rest] = first;
    let events = [
        format!("1 0 a x v={whole}"),
        format!("2 1 p x v={part}"),
        format!("3 2 p x v={rest}"),
        format!("4 3 b x w={second}"),
    ];
    let report = run_in("{}", &rules, &events.each_ref().map(String::as_str), 100);
    ["one#", "all#"].map(|id| {
        let mut created = report.created().iter();
        created.any(|one| one.event().id().starts_with(id))
    })
}

#[test]
fn a_difference_up_to_the_tolerance_is_accepted() {
    for (key, tolerance, first, second, expected) in [
        (
            "gt",
            "tolerance: 1",
            ["1000", "400", "600"],
            "999.99",
            false,
        ),
        ("gt", "tolerance: 1", ["1000", "400", "600"], "999", false),
        ("gt", "tolerance: 1", ["1000", "400", "600"], "998.99", true),
        ("gt", "tolerance: 1", ["900", "400", "500"], "1000", false),
        ("lt", "tolerance: 1", ["999", "400", "599"], "1000", false),
        (
            "lt",
            "tolerance: 1",
            ["998.99", "400", "598.99"],
            "1000",
            true,
        ),
        ("lt", "tolerance: 1", ["1300", "400", "900"], "1000", false),
        ("gt", "tolerance: 0", ["5", "2", "3"], "5", false),
        ("gt", "tolerance: 0", ["5.01", "2", "3.01"], "5", true),
        ("gt", "tolerance: 0.1", ["1.1", "0.5", "0.6"], "1.0", false),
        (
            "gt",
            "tolerance: 0.1",
            ["1.1000001", "0.5", "0.6000001"],
            "1",
            true,
        ),
        ("lt", "tolerance: 0.1", ["0.2", "0.1", "0.1"], "0.3", false),
        (
            "gt",
            "tolerance_percent: 2",
            ["1020", "1000", "20"],
            "1000",
            false,
        ),
        (
            "gt",
            "tolerance_percent: 2",
            ["1020.01", "1000", "20.01"],
            "1000",
            true,
        ),
        (
            "lt",
            "tolerance_percent: 2",
            ["980", "900", "80"],
            "1000",
            false,
        ),
        (
            "lt",
            "tolerance_percent: 2",
            ["979.99", "900", "79.99"],
            "1000",
            true,
        ),
        (
            "gt",
            "tolerance_percent: 0.7",
            ["100.7", "50.3", "50.4"],
            "100",
            false,
        ),
        (
            "gt",
            "tolerance_percent: 250",
            ["35", "30", "5"],
            "10",
            false,
        ),
        (
            "gt",
            "tolerance_percent: 250",
            ["35.1", "30", "5.1"],
            "10",
            true,
        ),
        (
            "gt",
            "tolerance_percent: 10",
            ["-9", "-4", "-5"],
            "-10",
            false,
        ),
        (
            "gt",
            "tolerance_percent: 10",
            ["-8.9", "-4", "-4.9"],
            "-10",
            true,
        ),
        (
            "lt",
            "tolerance_percent: 10",
            ["-11", "-4", "-7"],
            "-10",
            false,
        ),
        (
            "lt",
            "tolerance_percent: 10",
            ["-11.1", "-4", "-7.1"],
            "-10",
            true,
        ),
        (
            "gt",
            "tolerance_percent: 50",
            ["0.01", "0.01", "0"],
            "0",
            true,
        ),
        ("gt", "tolerance_percent: 50", ["0", "1", "-1"], "0", false),
    ] {
        let found = exceeds(key, tolerance, first, second);
        assert_eq!(found, [expected; 2], "{first:?} {key} {second} {tolerance}");
    }
    let large = ["900000000000002", "900000000000000", "2"];
    assert_eq!(
        exceeds("gt", "tolerance: 1", large, "900000000000000"),
        [true; 2]
    );
    assert_eq!(
        exceeds("gt", "tolerance: 2", large, "900000000000000"),
        [false; 2]
    );
    let largest = ["8000000000000002", "1", "1"];
    let second = "8000000000000000";
    assert!(exceeds("gt", "tolerance: 1", largest, second)[0]);
    assert!(!exceeds("gt", "tolerance: 2", largest, second)[0]);
    let text = ["text", "1", "2"];
    assert_eq!(exceeds("gt", "tolerance: 1", text, "text"), [false; 2]);
}

/// Compares decimal numbers with the same calculation in whole numbers.
#[test]
fn tolerances_agree_with_whole_numbers() {
    let mut seed: u64 = 11;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let decimal = |hundredths: i64| {
        let sign = if hundredths < 0 { "-" } else { "" };
        let number = hundredths.abs();
        format!("{sign}{}.{:02}", number / 100, number % 100)
    };
    let mut numbers = [0; 3];
    for i in 0..1_500 {
        let second = random(2_000_000) - 500_000;
        let accepted = random(3_000);
        let is_percent = i % 2 == 0;
        let (tolerance, limit) = if is_percent {
            let limit = second.abs() * accepted;
            (format!("tolerance_percent: {}", decimal(accepted)), limit)
        } else {
            (
                format!("tolerance: {}", decimal(accepted)),
                accepted * 10_000,
            )
        };
        let key = ["gt", "lt"][random(2) as usize];
        let sign = if key == "gt" { 1 } else { -1 };
        let nearby = random(5) - 2;
        let first = second + sign * (limit / 10_000 + nearby);
        let difference = sign * (first - second) * 10_000;
        let part = random(1_000_000);
        let whole = [first, part, first - part].map(decimal);
        let found = exceeds(
            key,
            &tolerance,
            whole.each_ref().map(String::as_str),
            &decimal(second),
        );
        let text = format!("{whole:?} {key} {} {tolerance}", decimal(second));
        assert_eq!(found, [difference > limit; 2], "{text}");
        numbers[usize::from(difference > limit)] += 1;
        numbers[2] += usize::from(difference == limit);
    }
    assert!(numbers.iter().all(|&number| number > 100), "{numbers:?}");
}

/// Compares the results and the pending rules with a direct calculation.
#[test]
fn compared_sums_agree_with_a_direct_calculation() {
    let rules = "
rules:
  - id: r
    events: [{ as: a, kind: a }, { as: b, kind: b, count: { gte: 2 } }, { as: c, kind: c, count: 0 }]
    relate:
      - { same: entity, of: [a, b] }
      - { sum: v, of: b, lt: { value: w, of: a } }
      - { same: entity, of: [a, c] }
    time: [{ from: a, to: b, min: -3m, max: 5m }, { from: a, to: c, max: 2m }]
    emit: { kind: f, entity: a }
";
    let mut seed: u64 = 3;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let mut numbers = [0; 2];
    for _ in 0..300 {
        let events: Vec<(i64, &str, &str, i64)> = (0..14)
            .map(|_| {
                let kind = ["a", "b", "b", "b", "c"][random(5) as usize];
                (
                    random(16),
                    kind,
                    ["x", "y"][random(2) as usize],
                    random(9) - 2,
                )
            })
            .collect();
        let lines: Vec<String> = (0..)
            .zip(&events)
            .map(|(i, (at, kind, entity, v))| format!("{i} {at} {kind} {entity} v={v} w={}", v + 4))
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let report = run_in("{}", rules, &lines, 12);
        let (mut decided, mut waiting) = (BTreeSet::new(), BTreeSet::new());
        for (i, &(at, _, entity, v)) in (0..).zip(&events).filter(|(_, one)| one.1 == "a") {
            let within = |kind: &str, first: i64, last: i64| -> Vec<(i32, i64)> {
                let all = (0..).zip(&events);
                let of = all.filter(|(_, one)| {
                    one.1 == kind && one.2 == entity && (at + first..=at + last).contains(&one.0)
                });
                of.map(|(i, one)| (i, one.3)).collect()
            };
            let counted = within("b", -3, 5);
            let sum: i64 = counted.iter().map(|(_, v)| v).sum();
            if counted.len() >= 2 && sum < v + 4 && within("c", 0, 2).is_empty() {
                if at + 5 <= 12 {
                    decided.insert(format!("r#{i}@{}", at + 5));
                } else {
                    waiting.insert(format!("{i}@{}", at + 5));
                }
            }
        }
        let minutes = |at: Timestamp| at.as_millis() / 60_000;
        let created: BTreeSet<String> = report
            .created()
            .iter()
            .map(|one| format!("{}@{}", one.event().id(), minutes(one.decided_at())))
            .collect();
        let pending: BTreeSet<String> = report
            .pending()
            .iter()
            .map(|one| format!("{}@{}", one.events()["a"][0], minutes(one.until())))
            .collect();
        assert_eq!(created, decided, "{lines:?}");
        assert_eq!(pending, waiting, "{lines:?}");
        numbers[0] += created.len();
        numbers[1] += pending.len();
    }
    assert!(numbers.iter().all(|&number| number > 50), "{numbers:?}");
}

/// Compares the results of two relations for random events, each with one of the values.
fn agree(
    functions: &Functions,
    values: &[&str],
    first: impl Fn(&[&str]) -> String,
    second: impl Fn(&[&str]) -> String,
) {
    let rules = |of: &dyn Fn(&[&str]) -> String| {
        format!(
            "
rules:
  - id: pair
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b }}, {{ as: c, kind: a }}]
    relate: [{}]
    time: [{{ from: a, to: b, max: 6m }}, {{ from: b, to: c, min: -3m, max: 6m }}]
    emit: {{ kind: pair, entity: b }}
  - id: counted
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b, count: {{ gte: 2 }}, span: 4m }}]
    relate: [{}]
    time: [{{ from: a, to: b, max: 8m }}]
    cause: a
  - id: absent
    events: [{{ as: a, kind: b }}, {{ as: b, kind: a, count: 0 }}]
    relate: [{}]
    time: [{{ from: a, to: b, min: -2m, max: 5m }}]
    emit: {{ kind: missing, entity: a }}
",
            of(&["a", "b", "c"]),
            of(&["b", "a"]),
            [of(&["a", "b"]), "{ same: v, of: [a] }".to_owned()].join(", ")
        )
    };
    let (first, second) = (rules(&first), rules(&second));
    let mut seed: u64 = 5;
    let mut random = |limit: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as i64 % limit
    };
    let mut created = [0; 2];
    let (mut incidents, mut waiting) = (0, 0);
    for _ in 0..300 {
        let events: Vec<String> = (0..10)
            .map(|i| {
                let (at, kind) = (random(16), ["a", "b"][random(2) as usize]);
                let value = values[random(values.len() as i64) as usize];
                format!("e{i} {at} {kind} n{}{value}", random(3))
            })
            .collect();
        let events: Vec<&str> = events.iter().map(String::as_str).collect();
        let report = run_with(functions.clone(), "{}", &first, &events, 17);
        let other = run_in("{}", &second, &events, 17);
        assert_eq!(report.incidents(), other.incidents(), "{events:?}");
        assert_eq!(report.created(), other.created(), "{events:?}");
        assert_eq!(report.pending(), other.pending(), "{events:?}");
        assert_eq!(report.unexplained(), other.unexplained(), "{events:?}");
        for finding in report.created() {
            created[usize::from(finding.rule() == "pair")] += 1;
        }
        incidents += report.incidents().len();
        waiting += report.pending().len();
    }
    assert!(
        created.iter().all(|&created| created > 50) && incidents > 50 && waiting > 20,
        "{created:?} {incidents} {waiting}"
    );
}

/// Each skipped rule with its limit or the skipped rules that create its events.
fn skipped(report: &Report) -> Vec<String> {
    let skipped = report.skipped().iter();
    skipped
        .map(|skipped| match skipped.reason() {
            SkipReason::MaxComparisons(limit) => format!("{}: {limit}", skipped.rule()),
            SkipReason::SkippedRules(rules) => format!("{}: {}", skipped.rule(), rules.join(" ")),
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn a_rule_above_the_limit_and_the_rules_that_use_it_have_no_result() {
    let rules = "
rules:
  - id: burst
    events: [{ as: a, kind: alarm }, { as: b, kind: alarm, count: { gte: 1 } }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 9m }]
    emit: { kind: alarm_burst, entity: a }
  - id: quiet
    events: [{ as: s, kind: start }, { as: b, kind: alarm_burst, count: 0 }]
    time: [{ from: s, to: b, max: 9m }]
    emit: { kind: quiet_start, entity: s }
  - id: quiet-day
    events: [{ as: q, kind: quiet_start, count: { gte: 1 }, span: 1d }]
    emit: { kind: quiet_day, entity: q }
  - id: started
    events: [{ as: s, kind: start }, { as: a, kind: alarm, count: { gte: 1 } }]
    time: [{ from: s, to: a, max: 9m }]
    cause: s
";
    let correlator = |limit| {
        let rules = RuleSet::from_yaml(rules).unwrap();
        let correlator = Correlator::new(rules, Topology::default()).unwrap();
        correlator.with_max_comparisons(limit)
    };
    let events = ["s 0 start e", "1 1 alarm e", "2 2 alarm e", "3 3 alarm e"];
    let run = |limit| {
        let events = events.iter().map(|line| event(line));
        correlator(limit).run(events, minute(60)).unwrap()
    };

    // Each of the 3 alarms is selected as `a` and compared with the later alarms.
    let report = run(3 + 6);
    assert_eq!(skipped(&report), [""; 0]);
    assert_eq!(report.created().len(), 2);
    assert_eq!(report.incidents()[0].events(), ["1", "2", "3"]);

    let report = run(3 + 5);
    let expected = ["burst: 8", "quiet: burst", "quiet-day: quiet"];
    assert_eq!(skipped(&report), expected);
    let required = |skipped: &Skipped| skipped.required_comparisons();
    let of_report: Vec<Option<u64>> = report.skipped().iter().map(required).collect();
    assert_eq!(of_report, [Some(9), None, None]);
    assert_eq!((report.created(), report.pending()), (&[][..], &[][..]));
    assert_eq!(report.incidents()[0].events(), ["1", "2", "3"]);
    assert_eq!(
        report.skipped()[1].to_string(),
        "rule `quiet` depends on skipped rules: `burst`"
    );

    let events = events.iter().map(|line| event(line));
    let correlator = correlator(8);
    let explainer = correlator.explainer(events, minute(60)).unwrap();
    let error = explainer.explain("burst", &["1", "2"]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "rule `burst` requires at least 9 comparisons, but the limit is 8"
    );
    assert!(
        explainer
            .explain("started", &["s", "1"])
            .unwrap()
            .is_match()
    );
}

#[test]
fn the_last_comparisons_are_counted_without_an_evaluation() {
    let count = |rule: &str, events: &[Event]| {
        let rules = RuleSet::from_yaml(&format!("rules: [{rule}]")).unwrap();
        let correlator = Correlator::new(rules, Topology::default()).unwrap();
        let run = |limit| {
            let correlator = correlator.clone().with_max_comparisons(limit);
            let report = correlator.run(events.to_vec(), minute(1000)).unwrap();
            report
                .skipped()
                .first()
                .and_then(Skipped::required_comparisons)
        };
        let required = run(200).unwrap();
        (required, run(required - 1).is_some(), run(required))
    };
    let events: Vec<Event> = (0..100)
        .map(|i| {
            let kind = ["a", "b"][i % 2];
            event(&format!("e{i} {} {kind} e #x #y", i / 10))
        })
        .collect();
    // 50 events `a`, each with the 50 events `b`.
    let two = "{ id: r, events: [{ as: a, kind: a }, { as: b, kind: b }],
        time: [{ from: a, to: b, min: -1h, max: 1h }], emit: { kind: o, entity: a } }";
    assert_eq!(count(two, &events), (50 + 50 * 50, true, None));
    let several = two.replace("kind: b }", "kind: b, count: { gte: 2 } }");
    assert_eq!(count(&several, &events), (50 + 50 * 50, true, None));

    // Each `a` has 2 tags in common with `b`, and the events are counted for each tag.
    let tags = several.replace("time:", "relate: [{ same: tag, of: [a, b] }], time:");
    assert_eq!(count(&tags, &events), (50 + 50 * (1 + 2 * 50), true, None));

    // Each `a` has at least 1 tag in common with `b`, and each `b` is compared once.
    let pairs = two.replace("time:", "relate: [{ same: tag, of: [a, b] }], time:");
    let mut tagged = events.clone();
    tagged.extend((0..30).map(|i| event(&format!("g{i} 0 b e #x"))));
    assert_eq!(count(&pairs, &tagged), (50 + 50 * 80, true, None));

    // The first `b` is sufficient, and the rule is evaluated twice.
    let absent = two.replace("kind: b }", "kind: b, count: 0 }");
    let mut many = events;
    many.extend((0..40).map(|i| event(&format!("f{i} 0 a e"))));
    assert_eq!(count(&absent, &many), (2 * (90 + 90), true, None));
    let further = "count: 0 }, { as: c, kind: b, count: { gte: 1 } }";
    let absent = absent.replace("count: 0 }", further);
    let absent = absent.replace("time: [", "time: [{ from: a, to: c, max: 1h }, ");
    assert_eq!(count(&absent, &many), (2 * (90 + 90), true, None));

    // The rule has further comparisons, because only 200 combinations of `a` and `b` are
    // evaluated.
    let three = "{ id: r, events: [{ as: a, kind: a }, { as: b, kind: b }, { as: c, kind: a }],
        time: [{ from: a, to: b, min: -1h, max: 1h }, { from: b, to: c, min: -1h, max: 1h }],
        emit: { kind: o, entity: a } }";
    let (required, is_skipped, next) = count(three, &many[..100]);
    assert!(required > 50 * 100 && is_skipped && next > Some(required));
}

#[test]
fn an_entry_with_few_related_events_is_compared_first() {
    // An item is related only to its part, and the time limit between order and item includes
    // all items.
    let rules = "rules: [{ id: r,
        events: [{ as: order, kind: order }, { as: part, kind: part }, { as: item, kind: item }],
        relate: [{ same: order, of: [order, part] }, { same: item, of: [part, item] }],
        time: [{ from: order, to: part, max: 2h }, { from: order, to: item, min: -2h, max: 2h }],
        emit: { kind: o, entity: order } }]";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let mut events = Vec::new();
    for i in 0..40 {
        events.push(event(&format!("o{i} {i} order e{i} order={i}")));
        for part in 3 * i..3 * (i + 1) {
            let item = part / 2;
            events.push(event(&format!("p{part} {i} part e order={i} item={item}")));
        }
    }
    events.extend((0..60).map(|item| event(&format!("i{item} {item} item e item={item}"))));
    let correlator = correlator.with_max_comparisons(40 + 40 * 3 + 120);
    let report = correlator.run(events, minute(1000)).unwrap();
    assert_eq!(report.skipped(), []);
    assert_eq!(report.created().len(), 120);
}

#[test]
fn matches_of_several_entries_agree_with_a_direct_calculation() {
    let rules = "rules: [{ id: r,
        events: [{ as: a, kind: a }, { as: b, kind: b }, { as: c, kind: c }, { as: d, kind: d }],
        relate: [{ same: p, of: [a, b] }, { same: q, of: [b, c] }, { different: entity, of: [a, d] },
        { shared: tag, of: [c, d] }, { value: size, of: d, gt: { value: size, of: a } }],
        time: [{ from: a, to: b, max: 20m }, { from: a, to: c, min: -6m, max: 6m },
        { from: b, to: d, max: 9m }], cause: a }]";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let mut seed: u64 = 11;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    let mut with_matches = 0;
    for round in 0..60 {
        let events: Vec<Event> = (0..40 + round)
            .map(|i| {
                let kind = ["a", "b", "c", "d", "a", "b", "c", "d", "d"][random(4 + round % 6)];
                let (at, entity) = (random(30), random(3));
                let (p, q, size) = (random(4), random(3), random(9));
                let (tag, other) = (random(4), random(4));
                event(&format!(
                    "e{i} {at} {kind} m{entity} p={p} q={q} size={size} #t{tag} #t{other}"
                ))
            })
            .collect();
        let of = |kind: &'static str| events.iter().filter(move |event| event.kind() == kind);
        let time = |from: &Event, to: &Event| to.at().as_millis() - from.at().as_millis();
        let mut expected = BTreeSet::new();
        for (a, b) in of("a").flat_map(|a| of("b").map(move |b| (a, b))) {
            for (c, d) in of("c").flat_map(|c| of("d").map(move |d| (c, d))) {
                if a.value("p") == b.value("p")
                    && b.value("q") == c.value("q")
                    && a.entity() != d.entity()
                    && !c.tags().is_disjoint(d.tags())
                    && d.value("size") > a.value("size")
                    && (0..=1_200_000).contains(&time(a, b))
                    && (-360_000..=360_000).contains(&time(a, c))
                    && (0..=540_000).contains(&time(b, d))
                {
                    expected.extend([b, c, d].map(|to| (a.id(), to.id())));
                }
            }
        }
        let report = correlator.run(events.clone(), minute(1000)).unwrap();
        let links = report.incidents().iter().flat_map(Incident::links);
        let links: BTreeSet<_> = links.map(|link| (link.cause(), link.effect())).collect();
        assert_eq!(links, expected, "{round}");
        with_matches += usize::from(!expected.is_empty());
    }
    assert!(with_matches > 20, "{with_matches}");
}

/// Returns the lowest limit at which the rule is not skipped.
fn comparisons(rule: &str, events: &[&str]) -> Option<u64> {
    let topology = Topology::from_yaml("links: [[p, on, q]]").unwrap();
    let rules = RuleSet::from_yaml(&format!("rules: [{rule}]")).unwrap();
    let correlator = Correlator::new(rules, topology).unwrap();
    (0..100).find(|&limit| {
        let correlator = correlator.clone().with_max_comparisons(limit);
        let events = events.iter().map(|line| event(line));
        let report = correlator.run(events, minute(60)).unwrap();
        report.skipped().is_empty()
    })
}

#[test]
fn all_steps_of_a_rule_are_counted() {
    // `a`, then 3 alarms at the same entity. Both evaluations are counted.
    let absent = "{ id: r, events: [{ as: a, kind: start }, { as: n, kind: alarm, count: 0 }],
        relate: [{ different: entity, of: [a, n] }], time: [{ from: a, to: n, max: 9m }],
        emit: { kind: o, entity: a } }";
    let events = ["s 0 start e", "1 1 alarm e", "2 2 alarm e", "3 3 alarm e"];
    assert_eq!(comparisons(absent, &events), Some(2 * (1 + 3)));

    // `a`, the second common tag, then one event for each tag.
    let tags =
        "{ id: r, events: [{ as: a, kind: start }, { as: b, kind: alarm, count: { gte: 1 } }],
        relate: [{ same: tag, of: [a, b] }], time: [{ from: a, to: b, max: 9m }],
        emit: { kind: o, entity: a } }";
    let events = ["s 0 start e #x #y", "1 1 alarm e #x", "2 2 alarm e #y"];
    assert_eq!(comparisons(tags, &events), Some(1 + 1 + 2));

    // The time of the assumed cause, then the alarm.
    let silent = "{ id: r, events: [{ as: c, kind: x, silent: allowed }, { as: b, kind: alarm }],
        relate: [{ linked: on, from: c, to: b }], time: [{ from: c, to: b, max: 9m }],
        cause: c }";
    assert_eq!(comparisons(silent, &["1 1 alarm q"]), Some(1 + 1));
}

#[test]
fn a_rule_without_a_result_is_skipped_above_the_default_limit() {
    let rules = "
rules:
  - id: three
    events:
      - { as: a, kind: k }
      - { as: b, kind: k }
      - { as: c, kind: k }
      - { as: n, kind: k, count: 0 }
    time: [{ from: a, to: b, max: 1h }, { from: a, to: c, max: 1h }, { from: a, to: n, max: 1h }]
    emit: { kind: o, entity: a }
  - id: tags
    events: [{ as: t, tag: x, count: { gte: 2 } }, { as: a, kind: k }]
    relate: [{ same: tag, of: [t, a] }, { different: kind, of: [t, a] }]
    time: [{ from: a, to: t, min: -1h, max: 1h }]
    emit: { kind: p, entity: a }
";
    let lines: Vec<String> = (0..1500)
        .map(|i| format!("e{i} {} k n{i} #x", i % 5))
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let report = run_in("{}", rules, &lines, 60);
    let limit = Correlator::DEFAULT_MAX_COMPARISONS;
    let expected = [format!("tags: {limit}"), format!("three: {limit}")];
    assert_eq!(skipped(&report), expected);
    assert!(report.created().is_empty() && report.pending().is_empty());
}

#[test]
fn a_limit_has_the_same_effect_as_the_removal_of_the_skipped_rules() {
    let topology = "
undirected: [on]
links: [[a, on, b], [b, on, c], [c, on, d]]
";
    let rules = [
        "  - id: burst
    events: [{ as: z, kind: z, count: { gte: 2 }, span: 4m }]
    relate: [{ same: tag, of: [z] }]
    emit: { kind: burst, entity: z }
",
        "  - id: calm
    events: [{ as: x, kind: x }, { as: b, kinds: [burst, y], count: 0 }]
    time: [{ from: x, to: b, max: 5m }]
    emit: { kind: calm, entity: x }
",
        "  - id: down
    events: [{ as: x, kind: x, silent: allowed }, { as: y, kind: y, count: { gte: 1 } }]
    relate: [{ linked: on, from: x, to: y, hops: 2 }]
    time: [{ from: x, to: y, max: 4m }]
    cause: x
",
        "  - id: follows
    events: [{ as: c, kinds: [calm, z] }, { as: y, kind: y }, { as: z, kind: z, count: { gte: 1 } }]
    relate: [{ same: tag, of: [y, z] }, { different: entity, of: [c, y] }]
    time: [{ from: c, to: y, max: 6m }, { from: y, to: z, min: -5m, max: 5m }]
    cause: c
",
    ];
    let ids = ["burst", "calm", "down", "follows"];
    let correlator = |is_kept: &dyn Fn(&str) -> bool, limit| {
        let kept = ids.iter().zip(rules).filter(|(id, _)| is_kept(id));
        let text: String = kept.map(|(_, rule)| rule).collect();
        let rules = match text.as_str() {
            "" => RuleSet::builder().build().unwrap(),
            _ => RuleSet::from_yaml(&format!("rules:\n{text}")).unwrap(),
        };
        let topology = Topology::from_yaml(topology).unwrap();
        let correlator = Correlator::new(rules, topology).unwrap();
        correlator.with_max_comparisons(limit)
    };
    let mut seed: u64 = 5;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    let mut counts: BTreeMap<Vec<String>, usize> = BTreeMap::new();
    let mut exact: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for _ in 0..25 {
        let events: Vec<Event> = (0..14)
            .map(|i| {
                let (at, kind) = (random(16), ["x", "y", "z", "z"][random(4)]);
                let tags = ["", "#s", "#s #t", "#t #u"][random(4)];
                event(&format!(
                    "e{i} {at} {kind} {} {tags}",
                    ["a", "b", "c", "d"][random(4)]
                ))
            })
            .collect();
        let run = |is_kept: &dyn Fn(&str) -> bool, limit| {
            let correlator = correlator(is_kept, limit);
            correlator.run(events.clone(), minute(14)).unwrap()
        };
        let mut before: Option<BTreeSet<String>> = None;
        for limit in (0..40).chain([60, 90, 140, 200, 300, u64::MAX]) {
            let report = run(&|_| true, limit);
            let skipped = report.skipped().iter().map(|one| one.rule().to_owned());
            let skipped: BTreeSet<String> = skipped.collect();
            assert!(before.is_none_or(|before| skipped.is_subset(&before)));
            for one in report.skipped().iter().filter(|_| limit % 5 == 0) {
                let Some(required) = one.required_comparisons() else {
                    continue;
                };
                assert!(required > limit, "{one}");
                let has_result = |limit| {
                    let report = run(&|_| true, limit);
                    report
                        .skipped()
                        .iter()
                        .all(|other| other.rule() != one.rule())
                };
                assert!(!has_result(required - 1), "{one}");
                let of_rule = exact.entry(one.rule().to_owned()).or_default();
                of_rule[usize::from(has_result(required))] += 1;
            }

            let complete = run(&|id| !skipped.contains(id), u64::MAX);
            assert!(complete.skipped().is_empty());
            assert_eq!(report.created(), complete.created(), "{skipped:?}");
            assert_eq!(report.pending(), complete.pending(), "{skipped:?}");
            assert_eq!(report.incidents(), complete.incidents(), "{skipped:?}");
            assert_eq!(report.unexplained(), complete.unexplained());

            let key = skipped.iter().cloned().collect();
            *counts.entry(key).or_default() += 1;
            before = Some(skipped);
        }
        assert_eq!(before, Some(BTreeSet::new()));
    }
    assert!(counts.len() >= 8, "{counts:?}");
    assert!(
        exact.len() == 4 && exact.values().all(|[_, exact]| *exact > 3),
        "{exact:?}"
    );
}

#[test]
fn a_correlator_can_be_used_after_a_panic_in_a_function() {
    let functions = Functions::new().with("checked", |events| {
        assert!(events[0].entity() != "x", "unexpected entity");
        true
    });
    let rules = RuleSet::from_yaml_with(
        "
rules:
  - id: r
    events: [{ as: a, kind: ask }]
    relate: [{ function: checked, of: [a] }]
    emit: { kind: z, entity: a }
",
        functions,
    )
    .unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let run = |line: &str| correlator.run([event(line)], minute(60)).unwrap();
    let expected = run("e1 0 ask y");
    assert_eq!(expected.created().len(), 1);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run("e1 0 ask x")));
    assert!(failed.is_err());
    assert_eq!(run("e1 0 ask y"), expected);
}

#[test]
fn only_events_that_a_relation_can_connect_are_counted() {
    let topology = "
links: [[n0, on, n1], [n2, on, n3], [n4, on, n5]]
origins: [n0, n2, n4]
groups: { site: { s0: [n0], s1: [n1], s2: [n2], s3: [n3], s4: [n4], s5: [n5] } }
";
    let topology = Topology::from_yaml(topology).unwrap();
    let count = |relation: &str, quantity: &str, entities: usize| {
        let rule = format!(
            "
rules:
  - id: r
    events: [{{ as: a, kind: k }}, {{ as: b, kind: k{quantity} }}]
    relate: [{relation}]
    time: [{{ from: a, to: b, min: -1h, max: 1h }}]
    emit: {{ kind: o, entity: a }}
"
        );
        let rules = RuleSet::from_yaml(&rule).unwrap();
        let correlator = Correlator::new(rules, topology.clone()).unwrap();
        let events: Vec<Event> = (0..12)
            .map(|i| {
                let entity = i % entities;
                event(&format!(
                    "e{i} {i} k n{entity} v={entity} w=1 #t{entity} #x #y"
                ))
            })
            .collect();
        (0..1000).find(|&limit| {
            let correlator = correlator.clone().with_max_comparisons(limit);
            let report = correlator.run(events.clone(), minute(600)).unwrap();
            report.skipped().is_empty()
        })
    };
    let several = ", count: { gte: 1 }";
    for relation in [
        "{ same: entity, of: [a, b] }",
        "{ same: v, of: [a, b] }",
        "{ same: { group: site }, of: [a, b] }",
        // The relation with the fewest values or events is used.
        "{ same: w, of: [a, b] }, { same: entity, of: [a, b] }",
        "{ same: entity, of: [a, b] }, { same: w, of: [a, b] }",
    ] {
        for quantity in ["", several] {
            assert_eq!(count(relation, quantity, 1), Some(12 + 12 * 12));
            assert_eq!(count(relation, quantity, 6), Some(12 + 12 * 2));
        }
    }
    for relation in [
        "{ same: tag, of: [a, b] }, { same: entity, of: [a, b] }",
        "{ same: entity, of: [a, b] }, { same: tag, of: [a, b] }",
    ] {
        assert_eq!(count(relation, "", 6), Some(12 + 12 * 2));
    }
    // The 6 events at the first entity of a link are compared with the 2 events at the
    // second entity.
    assert_eq!(
        count("{ linked: on, from: a, to: b }", several, 6),
        Some(12 + 6 * 2)
    );
    assert_eq!(
        count("{ linked: on, from: b, to: a }", several, 6),
        Some(12 + 6 * 2)
    );
    // The failure of the first or the second entity cuts off the second entity. With two
    // entities, the event `e0` is compared first, which is a related event for `n1` only.
    assert_eq!(
        count("{ cut_off: on, from: b, to: a }", several, 6),
        Some(12 + 6 * 2 + 2 * 4 + 4 * (1 + 4))
    );
}

#[test]
fn relations_with_several_values_agree_with_functions() {
    let text = "
undirected: [on]
links: [[x0, on, x1], [x1, on, x2], [x3, on, x4], [x0, net, x1], [x1, net, x2], [x0, net, x3], [x3, net, x2]]
origins: [x0]
groups: { site: { g: [x0, x1, x2], h: [x1, x2, x3], i: [x0] } }
";
    let topology = Topology::from_yaml(text).unwrap();
    let (groups, links, paths) = (topology.clone(), topology.clone(), topology);
    let functions = Functions::new()
        .with("tag", |events| {
            let mut tags = events[0].tags().iter();
            tags.any(|tag| events[1].tags().contains(tag))
        })
        .with("group", move |events| {
            let mut first = groups.groups_of(events[0].entity(), "site");
            first.any(|group| {
                let mut second = groups.groups_of(events[1].entity(), "site");
                second.any(|other| other == group)
            })
        })
        .with("linked", move |events| {
            let linked = links.linked(events[0].entity(), "on", 2);
            linked.contains(&events[1].entity())
        })
        .with("cut_off", move |events| {
            let cut_off = paths.cut_off_by(events[0].entity(), "net");
            cut_off.contains(&events[1].entity())
        });
    let rules = |ab: &str, ba: &str| {
        format!(
            "
rules:
  - id: pair
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b }}]
    relate: [{ab}]
    time: [{{ from: a, to: b, min: -9m, max: 9m }}]
    emit: {{ kind: pair, entity: a }}
  - id: absent
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b, count: 0 }}]
    relate: [{ab}]
    time: [{{ from: a, to: b, min: -4m, max: 5m }}]
    emit: {{ kind: missing, entity: a }}
  - id: absent-before
    events: [{{ as: a, kind: b }}, {{ as: b, kind: a, count: 0 }}]
    relate: [{ba}]
    time: [{{ from: a, to: b, min: -9m, max: 1m }}]
    emit: {{ kind: missing_before, entity: a }}
"
        )
    };
    let mut seed: u64 = 7;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut created: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for _ in 0..150 {
        let lines: Vec<String> = (0..14)
            .map(|i| {
                let kind = ["a", "b"][random(2) as usize];
                let tags = [" #p", " #q", " #r"].iter().filter(|_| random(3) == 0);
                let tags: String = tags.copied().collect();
                format!("e{i} {} {kind} x{}{tags}", random(20), random(5))
            })
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        for (name, forward, backward) in [
            (
                "tag",
                "{ same: tag, of: [a, b] }",
                "{ same: tag, of: [b, a] }",
            ),
            (
                "group",
                "{ same: { group: site }, of: [a, b] }",
                "{ same: { group: site }, of: [b, a] }",
            ),
            (
                "shared tag",
                "{ shared: tag, of: [a, b] }",
                "{ shared: tag, of: [b, a] }",
            ),
            (
                "shared group",
                "{ shared: { group: site }, of: [a, b] }",
                "{ shared: { group: site }, of: [b, a] }",
            ),
            (
                "linked",
                "{ linked: on, from: a, to: b, hops: 2 }",
                "{ linked: on, from: b, to: a, hops: 2 }",
            ),
            (
                "cut_off",
                "{ cut_off: net, from: a, to: b }",
                "{ cut_off: net, from: b, to: a }",
            ),
        ] {
            let function = |of: &str| {
                // `same` requires a value also for the entry that is not absent.
                let field = match name {
                    "tag" => ", { same: tag, of: [a] }",
                    "group" => ", { same: { group: site }, of: [a] }",
                    _ => "",
                };
                let function = name.trim_start_matches("shared ");
                format!("{{ function: {function}, of: [{of}] }}{field}")
            };
            let expected = rules(&function("a, b"), &function("b, a"));
            let expected = run_with(functions.clone(), text, &expected, &lines, 25);
            let report = run_in(text, &rules(forward, backward), &lines, 25);
            let ids = |report: &Report| -> BTreeSet<_> {
                let created = report.created().iter();
                created
                    .map(|one| {
                        (
                            one.rule().to_owned(),
                            one.events().clone(),
                            one.decided_at(),
                        )
                    })
                    .collect()
            };
            assert_eq!(ids(&report), ids(&expected), "{name}: {lines:?}");
            assert_eq!(report.pending(), expected.pending(), "{name}: {lines:?}");
            for finding in report.created() {
                *created
                    .entry((name, finding.rule().to_owned()))
                    .or_default() += 1;
            }
        }
    }
    assert!(
        created.len() == 18 && created.values().all(|&created| created > 30),
        "{created:?}"
    );
}

/// The rules `errors`, `quiet`, `large` and `other` for jobs. Only the first match has a
/// result, either because of `first_match` or because of `count: 0` for the previous results.
fn job_rules(is_group: bool, at: &str) -> String {
    let rules = [
        (
            "errors",
            "{ as: j, kind: job }, { as: e, kind: error, count: { gte: 2 } }",
            "{ same: entity, of: [j, e] }",
            "{ from: j, to: e, max: 3m }",
        ),
        (
            "quiet",
            "{ as: j, kinds: [job, task] }, { as: p, kind: ping, count: 0 }",
            "{ linked: uses, from: j, to: p }",
            "{ from: j, to: p, max: 4m }",
        ),
        (
            "large",
            "{ as: j, kind: job, value: { size: { gte: 5 } } }, { as: e, kind: error }",
            "{ different: entity, of: [j, e] }",
            "{ from: j, to: e, min: -2m, max: 1m }",
        ),
        ("other", "{ as: j, kinds: [job, task] }", "", ""),
    ];
    let mut text = String::from("rules:\n");
    if is_group {
        text += "  - first_match:\n";
    }
    for (i, (id, events, relate, time)) in rules.into_iter().enumerate() {
        let list = |first: &str, more: &dyn Fn(usize) -> String| {
            let more = (0..i).filter(|_| !is_group).map(more);
            let all = [first.to_owned()].into_iter().chain(more);
            all.filter(|one| !one.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let events = list(events, &|i| {
            format!("{{ as: x{i}, kind: result_{}, count: 0 }}", rules_ids()[i])
        });
        let relate = list(relate, &|i| format!("{{ same: number, of: [j, x{i}] }}"));
        let time = list(time, &|i| format!("{{ from: j, to: x{i}, max: 0m }}"));
        text += &format!(
            "      - id: {id}
        events: [{events}]
        relate: [{relate}]
        time: [{time}]
        emit: {{ kind: result_{id}, entity: j, keep: [number]{at} }}
"
        );
    }
    text.replace(
        "\n      - id",
        if is_group { "\n      - id" } else { "\n  - id" },
    )
    .replace("\n        ", if is_group { "\n        " } else { "\n    " })
}

fn rules_ids() -> [&'static str; 4] {
    ["errors", "quiet", "large", "other"]
}

const JOB_TOPOLOGY: &str = "links: [[x, uses, y], [y, uses, z], [z, uses, x]]";

/// Creates 10 events within 12 minutes.
fn random_jobs(random: &mut impl FnMut(u64) -> u64) -> Vec<String> {
    let events = (0..10).map(|i| {
        let kind = ["job", "job", "task", "error", "error", "ping"][random(6) as usize];
        let entity = ["x", "y", "z"][random(3) as usize];
        let size = random(10);
        format!("e{i} {} {kind} {entity} number={i} size={size}", random(12))
    });
    events.collect()
}

#[test]
fn a_group_agrees_with_rules_that_exclude_the_previous_results() {
    let mut seed: u64 = 3;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let (group, separate) = (job_rules(true, ", at: j"), job_rules(false, ", at: j"));
    let results = |rules: &str, lines: &[&str]| -> BTreeSet<_> {
        let report = run_in(JOB_TOPOLOGY, rules, lines, 100);
        let created = report.created().iter().map(|finding| {
            let mut events = finding.events().clone();
            events.retain(|name, _| !name.starts_with('x'));
            (finding.rule().to_owned(), events, finding.event().at())
        });
        created.collect()
    };
    let mut created: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..300 {
        let lines = random_jobs(&mut random);
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let of_group = results(&group, &lines);
        assert_eq!(of_group, results(&separate, &lines), "{lines:?}");
        for (rule, ..) in of_group {
            *created.entry(rule).or_default() += 1;
        }
    }
    assert!(
        created.len() == 4 && created.values().all(|&created| created > 20),
        "{created:?}"
    );
}

/// A result is never withdrawn, and each job has either a result or a pending rule.
#[test]
fn a_group_waits_until_the_previous_rules_are_decided() {
    let mut seed: u64 = 13;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let users = "
  - id: without-other
    events: [{ as: t, kinds: [job, task] }, { as: r, kind: result_other, count: 0 }]
    relate: [{ same: number, of: [t, r] }]
    time: [{ from: t, to: r, min: -1m, max: 1m }]
    emit: { kind: classified, entity: t }
";
    let mut waiting = 0;
    for at in ["", ", at: j", ", at: e"] {
        let rules = job_rules(true, "").replace(
            "kind: result_large, entity: j, keep: [number]",
            &format!("kind: result_large, entity: j, keep: [number]{at}"),
        );
        let at = if at == ", at: j" { at } else { "" };
        let rules = rules.replace(
            "kind: result_other, entity: j, keep: [number]",
            &format!("kind: result_other, entity: j, keep: [number]{at}"),
        ) + users;
        for _ in 0..40 {
            let lines = random_jobs(&mut random);
            let run = |as_of: i64| {
                let known = lines.iter().map(String::as_str);
                let known: Vec<&str> = known
                    .filter(|line| event(line).at() <= minute(as_of))
                    .collect();
                (known.len(), run_in(JOB_TOPOLOGY, &rules, &known, as_of))
            };
            let (_, last) = run(60);
            for as_of in 0..25 {
                let (known, report) = run(as_of);
                let expected: Vec<_> = last
                    .created()
                    .iter()
                    .filter(|finding| finding.decided_at() <= minute(as_of))
                    .map(|finding| (finding.rule(), finding.event().at(), finding.decided_at()))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let created: Vec<_> = report
                    .created()
                    .iter()
                    .map(|finding| (finding.rule(), finding.event().at(), finding.decided_at()))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                assert_eq!(created, expected, "{as_of}: {lines:?}");

                let mut classified: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
                for finding in report.created() {
                    if let Some(job) = finding.events().get("j") {
                        classified
                            .entry(&job[0])
                            .or_default()
                            .insert(finding.rule());
                    }
                }
                let mut pending = BTreeSet::new();
                for one in report.pending().iter().filter(|one| one.rule() == "other") {
                    assert!(one.until() > minute(as_of));
                    pending.insert(one.events()["j"][0].as_str());
                }
                waiting += pending.len();
                for line in &lines {
                    let event = event(line);
                    if event.at() > minute(as_of) || !["job", "task"].contains(&event.kind()) {
                        continue;
                    }
                    let rules = classified.get(event.id()).map_or(0, BTreeSet::len);
                    let is_pending = usize::from(pending.contains(event.id()));
                    assert_eq!(
                        rules + is_pending,
                        1,
                        "{as_of}, {known}: {event:?} {lines:?}"
                    );
                }
            }
        }
    }
    assert!(waiting > 1000, "{waiting}");
}

#[test]
fn an_explanation_of_a_group_agrees_with_its_results() {
    let mut seed: u64 = 17;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let rules = RuleSet::from_yaml(&job_rules(true, "")).unwrap();
    let topology = Topology::from_yaml(JOB_TOPOLOGY).unwrap();
    let correlator = Correlator::new(rules, topology).unwrap();
    let mut matched = [0; 2];
    for _ in 0..40 {
        let lines = random_jobs(&mut random);
        let events: Vec<Event> = lines.iter().map(|line| event(line)).collect();
        let report = correlator.run(events.clone(), minute(12)).unwrap();
        let explainer = correlator.explainer(events.clone(), minute(12)).unwrap();
        for event in &events {
            for rule in rules_ids() {
                let has_result = report.created().iter().any(|finding| {
                    finding.rule() == rule
                        && finding
                            .events()
                            .values()
                            .flatten()
                            .any(|id| id == event.id())
                });
                let explanation = explainer.explain(rule, &[event.id()]).unwrap();
                let selects_only_as_absent = rule == "quiet" && event.kind() == "ping";
                if !selects_only_as_absent {
                    assert_eq!(
                        explanation.is_match(),
                        has_result,
                        "{explanation:?} {lines:?}"
                    );
                    matched[usize::from(has_result)] += 1;
                }
            }
        }
    }
    assert!(matched.iter().all(|&matched| matched > 100), "{matched:?}");
}

#[test]
fn an_event_without_an_identifying_value_has_one_result() {
    let rules = "
rules:
  - first_match:
      - id: short
        events: [{ as: j, kind: job, value: { minutes: { lt: 10 } } }]
        emit: { kind: short_job, entity: j }
      - id: medium
        events: [{ as: j, kind: job, value: { minutes: { lt: 60 } } }]
        emit: { kind: medium_job, entity: j }
      - id: other
        events: [{ as: j, kind: job }]
        emit: { kind: long_job, entity: j }
";
    let events = [
        "a 0 job x minutes=5",
        "b 0 job x minutes=5",
        "c 0 job x minutes=30",
        "d 0 job x minutes=90",
        "e 0 job x",
    ];
    let report = run_in("{}", rules, &events, 0);
    let ids: Vec<&str> = report
        .created()
        .iter()
        .map(|one| one.event().id())
        .collect();
    assert_eq!(
        ids,
        ["short#a", "short#b", "medium#c", "other#d", "other#e"]
    );
    assert!(report.pending().is_empty() && report.unexplained().is_empty());
}

/// The rule has one result for two events, because both orders contain the same events.
#[test]
fn both_events_of_a_pair_have_a_result() {
    let rules = "
rules:
  - first_match:
      - id: pair
        events: [{ as: a, kind: k }, { as: b, kind: k }]
        relate: [{ same: entity, of: [a, b] }]
        time: [{ from: a, to: b, min: -5m, max: 5m }]
        emit: { kind: pair, entity: a }
      - id: alone
        events: [{ as: a, kind: k }]
        emit: { kind: alone, entity: a }
";
    let report = run_in("{}", rules, &["a 0 k x", "b 1 k x", "c 2 k y"], 60);
    let ids: Vec<&str> = report
        .created()
        .iter()
        .map(|one| one.event().id())
        .collect();
    assert_eq!(ids, ["pair#a+b", "alone#c"]);
}

#[test]
fn the_following_rules_of_a_skipped_rule_are_skipped() {
    let rules = "
rules:
  - first_match:
      - id: first
        events: [{ as: a, kind: k, value: { v: { gte: 5 } } }]
        emit: { kind: o, entity: a }
      - id: pair
        events: [{ as: a, kind: k }, { as: b, kind: k }]
        time: [{ from: a, to: b, max: 1h }]
        emit: { kind: p, entity: a }
      - id: rest
        events: [{ as: a, kind: k }]
        emit: { kind: q, entity: a }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap().with_max_comparisons(3);
    let events = ["a 0 k x v=7", "b 1 k x v=1", "c 2 k x v=1"].map(event);
    let report = correlator.run(events, minute(100)).unwrap();
    assert_eq!(skipped(&report), ["pair: 3", "rest: pair"]);
    assert_eq!(found(&report), ["x@0: a"]);
}

#[test]
fn a_group_waits_only_for_rules_that_can_match_the_event() {
    let rules = "
rules:
  - first_match:
      - id: failed
        events: [{ as: j, kind: job, value: { size: { gte: 5 } } }, { as: e, kind: error }]
        time: [{ from: j, to: e, max: 10m }]
        emit: { kind: failed, entity: j }
      - id: silent
        events: [{ as: j, kind: job }, { as: p, kind: ping, count: 0 }]
        time: [{ from: j, to: p, max: 3m }]
        emit: { kind: silent, entity: j }
";
    let events = ["a 0 job x size=1", "b 0 job y size=9"];
    let report = run_in("{}", rules, &events, 1);
    let until = |report: &Report| -> Vec<(String, i64)> {
        let pending = report.pending().iter();
        let until = |at: Timestamp| at.as_millis() / 60_000;
        pending
            .map(|one| (one.events()["j"][0].clone(), until(one.until())))
            .collect()
    };
    assert_eq!(until(&report), [("a".to_owned(), 3), ("b".to_owned(), 10)]);
    let report = run_in("{}", rules, &events, 3);
    assert_eq!(found(&report), ["x@3: a"]);
    assert_eq!(until(&report), [("b".to_owned(), 10)]);
    assert_eq!(
        found(&run_in("{}", rules, &events, 10)),
        ["x@3: a", "y@10: b"]
    );
}

#[test]
fn an_event_after_the_time_of_the_evaluation_can_complete_a_match() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: pair, entity: a }
";
    let report = run_in("{}", rules, &["a 0 a x", "b 5 b x"], 2);
    assert_eq!(found(&report), ["x@5: a b"]);
    assert!(report.pending().is_empty());
}

#[test]
fn a_shared_group_relates_all_members_of_the_groups() {
    let topology = "groups: { line: { l1: [press-1, press-2], l2: [press-1, press-3] } }";
    let rules = |count: &str| {
        format!(
            "
rules:
  - id: neighbors
    events: [{{ as: jam, kind: jam }}, {{ as: slow, kind: slow, count: {count} }}]
    relate:
      - {{ shared: {{ group: line }}, of: [jam, slow] }}
      - {{ different: entity, of: [jam, slow] }}
    time: [{{ from: jam, to: slow, max: 5m }}]
    emit: {{ kind: neighbors, entity: jam }}
"
        )
    };
    let events = [
        "j1 0 jam press-1",
        "s2 1 slow press-2",
        "s3 2 slow press-3",
        "j9 120 jam press-9",
        "s9 121 slow press-9",
        "s8 121 slow press-8",
    ];
    let run = |count: &str| found(&run_in(topology, &rules(count), &events, 200));
    assert_eq!(run("{ gte: 1 }"), ["press-1@1: j1 s2 s3"]);
    assert_eq!(run("{ gte: 2 }"), ["press-1@2: j1 s2 s3"]);
    assert_eq!(run("0"), ["press-9@125: j9"]);
}

#[test]
fn three_entries_share_a_value_in_pairs() {
    let rules = |relation: &str| {
        format!(
            "
rules:
  - id: three
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b }}, {{ as: c, kind: c }}]
    relate: [{{ {relation}: tag, of: [a, b, c] }}]
    time: [{{ from: a, to: b, max: 5m }}, {{ from: a, to: c, max: 5m }}]
    emit: {{ kind: three, entity: a }}
"
        )
    };
    let events = [
        "a 0 a x #p #q",
        "b 1 b x #q #r",
        "c 2 c x #r #p",
        "d 3 c x #r",
    ];
    assert_eq!(run(&rules("shared"), &events), ["x@2: a b c"]);
    assert!(run(&rules("same"), &events).is_empty());
}

#[test]
fn ignored_values_are_not_shared() {
    let rules = "
ignore: [{ same: tag, values: [p] }]
rules:
  - id: pair
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    relate: [{ shared: tag, of: [a, b] }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: pair, entity: a }
";
    let events = ["a 0 a x #p #q", "b 1 b x #p", "c 2 b x #p #q"];
    assert_eq!(run(rules, &events), ["x@2: a c"]);
}

/// Each excluded result as `rule at entity@minute: ids (reason)`.
fn excluded(report: &Report) -> Vec<String> {
    let line = |one: &Excluded| {
        let at = one.at().map(|at| at.as_millis() / 60_000);
        let at = at.map_or_else(|| "-".to_owned(), |at| at.to_string());
        let events = one.events().join(" ");
        format!(
            "{} at {}@{at}: {events} ({})",
            one.rule(),
            one.entity(),
            one.reason()
        )
    };
    report.excluded().iter().map(line).collect()
}

#[test]
fn exceptions_exclude_results_by_entity_value_and_period() {
    let rules = "
exceptions:
  - { rules: [full], entities: [test-1, test-2], reason: test machine }
  - { values: { user: [guest, 7] }, reason: shared account }
  - entities: [web-1]
    valid: { from: 1970-01-01T00:10:00Z, until: 1970-01-01T00:20:00Z }
    reason: maintenance
rules:
  - { id: full, events: [{ as: d, kind: full }], emit: { kind: disk_full, entity: d } }
  - { id: login, events: [{ as: l, kind: login }], emit: { kind: logged_in, entity: l } }
";
    let events = [
        "a 0 full test-1",
        "b 0 login test-1",
        "c 0 login db user=guest",
        "d 0 login db user=7",
        "e 0 login db user=other",
        "f 9 full web-1",
        "g 10 full web-1",
        "h 19 login web-1",
        "i 20 full web-1",
        "j 15 full web-2",
    ];
    let report = run_in("{}", rules, &events, 20);
    assert_eq!(
        excluded(&report),
        [
            "full at test-1@0: a (test machine)",
            "full at web-1@10: g (maintenance)",
            "login at db@0: c (shared account)",
            "login at db@0: d (shared account)",
            "login at web-1@19: h (maintenance)",
        ]
    );
    assert_eq!(
        found(&report),
        [
            "web-1@9: f",
            "web-2@15: j",
            "web-1@20: i",
            "test-1@0: b",
            "db@0: e"
        ]
    );
    assert!(report.unexplained().is_empty());
}

#[test]
fn an_exception_requires_that_all_events_of_a_count_satisfy_it() {
    let rules = "
exceptions: [{ values: { user: [guest] }, reason: shared account }]
rules:
  - id: repeated
    events: [{ as: f, kind: failed, count: { gte: 2 }, span: 5m }]
    relate: [{ same: entity, of: [f] }]
    emit: { kind: repeated, entity: f }
";
    let events = [
        "a 0 failed x user=guest",
        "b 1 failed x user=guest",
        "c 0 failed y user=other",
        "d 1 failed y user=guest",
    ];
    let report = run_in("{}", rules, &events, 20);
    assert_eq!(excluded(&report), ["repeated at x@1: a b (shared account)"]);
    assert_eq!(found(&report), ["y@1: c d"]);
}

/// Neither the following rules of a list nor the rules that use the created event have a
/// result.
#[test]
fn other_rules_do_not_replace_an_excluded_result() {
    let rules = "
exceptions: [{ rules: [short], entities: [test], reason: test machine }]
rules:
  - first_match:
      - id: short
        events: [{ as: j, kind: job, value: { minutes: { lt: 10 } } }]
        emit: { kind: short_job, entity: j }
      - { id: other, events: [{ as: j, kind: job }], emit: { kind: long_job, entity: j } }
  - { id: follows, events: [{ as: s, kind: short_job }], emit: { kind: alert, entity: s } }
";
    let events = [
        "a 0 job test minutes=5",
        "b 0 job live minutes=5",
        "c 0 job test minutes=20",
    ];
    let report = run_in("{}", rules, &events, 0);
    assert_eq!(excluded(&report), ["short at test@0: a (test machine)"]);
    let created = report.created().iter();
    let ids: Vec<&str> = created.map(|one| one.event().id()).collect();
    assert_eq!(ids, ["short#b", "follows#short#b", "other#c"]);
    assert!(report.unexplained().is_empty());
}

#[test]
fn an_exception_excludes_a_cause_and_another_cause_remains() {
    let topology = "links: [[db, feeds, web], [lb, feeds, web]]";
    let rules = "
exceptions: [{ entities: [db], reason: maintenance }]
rules:
  - id: slows
    events: [{ as: c, kind: peak }, { as: s, kind: slow, count: { gte: 1 } }]
    relate: [{ linked: feeds, from: c, to: s }]
    time: [{ from: c, to: s, max: 10m }]
    cause: c
";
    let run = |events: &[&str]| run_in(topology, rules, events, 60);
    let report = run(&["p 0 peak db", "s 1 slow web", "t 2 slow web", "u 3 slow db"]);
    assert_eq!(excluded(&report), ["slows at db@0: p s t (maintenance)"]);
    assert_eq!(report.incidents(), []);
    assert_eq!(report.unexplained(), ["u"]);

    let report = run(&["p 0 peak db", "q 0 peak lb", "s 1 slow web"]);
    assert_eq!(excluded(&report), ["slows at db@0: p s (maintenance)"]);
    let [incident] = report.incidents() else {
        panic!("{:?}", report.incidents());
    };
    let causes: Vec<&str> = incident.causes().iter().map(Cause::id).collect();
    assert_eq!(causes, ["q"]);
}

/// The period refers to the first explained event, because the cause has no time.
#[test]
fn an_exception_excludes_a_cause_without_an_event() {
    let topology = "
origins: [noc]
links: [[noc, feeds, a], [a, feeds, b]]
";
    let rules = "
exceptions:
  - entities: [a, b]
    valid: { until: 1970-01-01T01:00:00Z }
    reason: maintenance
rules:
  - id: down
    events:
      - { as: d, kind: device_down, silent: allowed }
      - { as: u, kind: unreachable, count: { gte: 1 } }
    relate: [{ cut_off: feeds, from: d, to: u }]
    time: [{ from: d, to: u, min: -1m, max: 5m }]
    cause: d
";
    let report = run_in(
        topology,
        rules,
        &["u 10 unreachable b", "v 60 unreachable b"],
        90,
    );
    assert_eq!(
        excluded(&report),
        [
            "down at a@-: u (maintenance)",
            "down at b@-: u (maintenance)"
        ]
    );
    assert_eq!(report.incidents().len(), 1);
    assert_eq!(report.incidents()[0].events(), ["v"]);
    assert!(report.unexplained().is_empty());

    let events = ["u 58 unreachable b", "v 61 unreachable b"];
    let report = run_in(topology, rules, &events, 90);
    assert_eq!(excluded(&report)[0], "down at a@-: u v (maintenance)");
}

/// The created event of another rule is used by the excluded result, and is no finding.
#[test]
fn an_excluded_result_uses_its_events() {
    let rules = "
exceptions: [{ rules: [second], entities: [x], reason: known }]
rules:
  - { id: first, events: [{ as: a, kind: k }], emit: { kind: m, entity: a } }
  - { id: second, events: [{ as: a, kind: m }], emit: { kind: n, entity: a } }
";
    let report = run_in("{}", rules, &["a 0 k x", "b 0 k y"], 0);
    assert_eq!(excluded(&report), ["second at x@0: first#a (known)"]);
    let findings: Vec<&str> = report.findings().map(|one| one.event().id()).collect();
    assert_eq!(findings, ["second#first#b"]);

    let rules = "
exceptions: [{ rules: [cause], entities: [x], reason: known }]
rules:
  - { id: first, events: [{ as: a, kind: k }], emit: { kind: m, entity: a } }
  - id: cause
    events: [{ as: c, kind: peak }, { as: a, kind: m }]
    relate: [{ same: entity, of: [c, a] }]
    time: [{ from: c, to: a, max: 5m }]
    cause: c
";
    let events = ["p 0 peak x", "a 1 k x", "b 1 k y"];
    let report = run_in("{}", rules, &events, 1);
    assert_eq!(excluded(&report), ["cause at x@0: p first#a (known)"]);
    let findings: Vec<&str> = report.findings().map(|one| one.event().id()).collect();
    assert_eq!(findings, ["first#b"]);
    assert!(report.unexplained().is_empty());
}

/// Compares rules with exceptions with the same rules without exceptions.
#[test]
fn exceptions_agree_with_a_selection_of_all_results() {
    let topology = "links: [[x0, feeds, x1], [x1, feeds, x2], [x2, feeds, x0]]";
    let emits = "
  - id: pair
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 9m }]
    emit: { kind: o, entity: b }
  - id: absent
    events: [{ as: a, kind: a }, { as: b, kind: b, count: 0 }]
    relate: [{ same: v, of: [a, b] }]
    time: [{ from: a, to: b, max: 9m }]
    emit: { kind: p, entity: a }
";
    let cause = |function: &str| {
        format!(
            "
  - id: feeds
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b }}]
    relate: [{{ linked: feeds, from: a, to: b }}{function}]
    time: [{{ from: a, to: b, max: 9m }}]
    cause: a
"
        )
    };
    let exceptions = "
exceptions:
  - { entities: [x1], values: { v: [1] }, reason: first }
  - { entities: [x0, x2], valid: { from: 1970-01-01T00:20:00Z }, reason: second }
rules:";
    let applies = |entity: &str, value: Option<&Value>, at: Timestamp| match entity {
        "x1" => value == Some(&Value::from(Number::new(1.0).unwrap())),
        _ => at >= minute(20),
    };
    let mut seed: u64 = 61;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let (mut kept, mut removed, mut incidents) = (0, 0, 0);
    for _ in 0..300 {
        let lines: Vec<String> = (0..10)
            .map(|i| {
                let kind = ["a", "b"][random(2) as usize];
                let (at, entity, value) = (random(40), random(3), random(3));
                format!("e{i} {at} {kind} x{entity} v={value}")
            })
            .collect();
        let events: Vec<&str> = lines.iter().map(String::as_str).collect();
        let by_id: BTreeMap<String, Event> = events
            .iter()
            .map(|line| (event(line).id().to_owned(), event(line)))
            .collect();
        let all = run_in(topology, &format!("rules:{emits}"), &events, 60);
        let some = run_in(topology, &format!("{exceptions}{emits}"), &events, 60);
        let (mut expected, mut expected_excluded) = (Vec::new(), Vec::new());
        for one in all.created() {
            let entry = if one.rule() == "pair" { "b" } else { "a" };
            let base = &by_id[&one.events()[entry][0]];
            if applies(base.entity(), base.value("v"), base.at()) {
                let ids: BTreeSet<&String> = one.events().values().flatten().collect();
                expected_excluded.push((one.rule(), base.entity(), Some(base.at()), ids));
            } else {
                expected.push(one.clone());
            }
        }
        assert_eq!(some.created(), expected, "{events:?}");
        let found = some.excluded().iter();
        let found: Vec<_> = found
            .map(|one| {
                (
                    one.rule(),
                    one.entity(),
                    one.at(),
                    one.events().iter().collect(),
                )
            })
            .collect();
        assert_eq!(found, expected_excluded, "{events:?}");
        assert_eq!(some.unexplained(), all.unexplained(), "{events:?}");
        kept += expected.len();
        removed += expected_excluded.len();

        let functions = Functions::new().with("is_kept", move |events| {
            !applies(events[0].entity(), events[0].value("v"), events[0].at())
        });
        let kept_by_function = cause(", { function: is_kept, of: [a] }");
        let rules = format!("rules:{kept_by_function}");
        let expected = run_with(functions, topology, &rules, &events, 60);
        let with_exceptions = format!("{exceptions}{}", cause(""));
        let some = run_in(topology, &with_exceptions, &events, 60);
        assert_eq!(some.incidents(), expected.incidents(), "{events:?}");
        let of_excluded: BTreeSet<&String> =
            some.excluded().iter().flat_map(Excluded::events).collect();
        let unexplained = expected.unexplained().iter();
        let unexplained: Vec<&String> =
            unexplained.filter(|id| !of_excluded.contains(id)).collect();
        assert_eq!(some.unexplained().iter().collect::<Vec<_>>(), unexplained);
        incidents += some.incidents().len();
    }
    assert!(
        kept > 100 && removed > 100 && incidents > 100,
        "{kept} {removed} {incidents}"
    );
}

/// Each provisional result as `rule at entity@minute, until minute: ids`.
fn provisional(report: &Report) -> Vec<String> {
    let line = |one: &Provisional| {
        let minutes = |at: Timestamp| at.as_millis() / 60_000;
        let ids: Vec<&String> = one.events().values().flatten().collect();
        let ids: Vec<&str> = ids.into_iter().map(String::as_str).collect();
        format!(
            "{} at {}@{}, until {}: {}",
            one.rule(),
            one.event().entity(),
            minutes(one.event().at()),
            minutes(one.until()),
            ids.join(" ")
        )
    };
    report.provisional().iter().map(line).collect()
}

const ABORTED_JOBS: &str = "
rules:
  - first_match:
      - id: aborted-job
        provisional: true
        events:
          - { as: s, kind: job_started }
          - { as: a, kind: job_aborted }
          - { as: c, kind: job_completed, count: 0 }
        relate: [{ same: job, of: [s, a, c] }]
        time: [{ from: s, to: a, max: 1d }, { from: s, to: c, max: 1d }]
        emit: { kind: aborted_job, entity: s, at: s, keep: [job] }
      - id: slow-job
        events:
          - { as: s, kind: job_started }
          - { as: c, kind: job_completed, count: 0 }
        relate: [{ same: job, of: [s, c] }]
        time: [{ from: s, to: c, max: 5m }]
        emit: { kind: slow_job, entity: s }
  - id: reported
    events: [{ as: j, kinds: [aborted_job, slow_job] }]
    emit: { kind: reported_job, entity: j }
";

#[test]
fn a_result_is_provisional_until_the_rule_is_decided() {
    let events = [
        "s1 0 job_started x job=A",
        "s2 1 job_started x job=B",
        "a1 2 job_aborted x job=A",
        "s3 8 job_started x job=C",
    ];
    let known = |as_of: i64| -> Vec<&str> {
        let known = events.iter().copied();
        known
            .filter(|line| event(line).at() <= minute(as_of))
            .collect()
    };
    let run = |as_of: i64| run_in("{}", ABORTED_JOBS, &known(as_of), as_of);
    let aborted = "aborted-job at x@0, until 1440: a1 s1";
    let slow = "slow-job at x@1441, until 1441: s2";
    assert!(provisional(&run(1)).is_empty());
    assert_eq!(provisional(&run(4)), [aborted]);
    assert_eq!(provisional(&run(5)), [aborted], "job A has one result");
    assert_eq!(provisional(&run(6)), [aborted, slow]);

    let report = run(10);
    assert_eq!(provisional(&report), [aborted, slow]);
    assert_eq!(report.created(), []);
    assert_eq!(report.unexplained(), ["s1", "s2", "a1", "s3"]);
    assert_eq!(
        pending(&report),
        [
            "aborted-job@1440: a1 s1",
            "slow-job@1440: s1",
            "slow-job@1441: s2",
            "slow-job@1448: s3",
        ]
    );

    let last = run(1441);
    assert_eq!(
        provisional(&last),
        ["slow-job at x@1448, until 1448: s3"],
        "decided results are not provisional"
    );
    for (one, id) in report.provisional().iter().zip(["#s1+a1", "#s2"]) {
        let mut created = last.created().iter();
        let created = created.find(|created| created.rule() == one.rule());
        let created = created.expect("a result");
        assert_eq!(created.event(), one.event());
        assert_eq!(created.decided_at(), one.until());
        assert_eq!(created.events(), one.events());
        assert_eq!(created.version(), one.version());
        assert_eq!(one.event().id(), format!("{}{id}", one.rule()));
    }
    assert!(provisional(&run(1448)).is_empty());

    let mut completed = known(10);
    completed.push("c1 9 job_completed x job=A");
    let report = run_in("{}", ABORTED_JOBS, &completed, 10);
    assert_eq!(
        provisional(&report),
        ["slow-job at x@1440, until 1440: s1", slow],
        "job A was completed after more than 5 minutes"
    );
}

#[test]
fn an_exception_excludes_a_provisional_result() {
    let exception = "exceptions: [{ rules: [aborted-job], entities: [x], reason: test }]";
    let rules = format!("{exception}{ABORTED_JOBS}");
    let events = ["s1 0 job_started x job=A", "a1 2 job_aborted x job=A"];
    let report = run_in("{}", &rules, &events, 10);
    assert!(
        provisional(&report).is_empty(),
        "the next rule does not replace the result"
    );
    assert!(report.excluded().is_empty());
    assert_eq!(pending(&report).len(), 2);
    let events = ["s1 0 job_started y job=A", "a1 2 job_aborted y job=A"];
    let report = run_in("{}", &rules, &events, 10);
    assert_eq!(
        provisional(&report),
        ["aborted-job at y@0, until 1440: a1 s1"]
    );
}

#[test]
fn a_rule_outside_of_a_group_has_provisional_results_only_on_request() {
    let rules = |key: &str| {
        format!(
            "
rules:
  - id: pair
    {key}
    events: [{{ as: a, kind: x }}, {{ as: b, kind: x }}, {{ as: c, kind: y, count: 0 }}]
    relate: [{{ same: entity, of: [a, b] }}]
    time: [{{ from: a, to: b, min: -5m, max: 5m }}, {{ from: a, to: c, max: 10m }}]
    emit: {{ kind: pair, entity: a }}
"
        )
    };
    let events = ["1 0 x s", "2 2 x s"];
    let run = |key: &str| run_in("{}", &rules(key), &events, 5);
    assert_eq!(
        provisional(&run("provisional: true")),
        ["pair at s@10, until 10: 1 2"]
    );
    for key in ["", "provisional: false"] {
        assert!(provisional(&run(key)).is_empty());
        assert_eq!(pending(&run(key)), ["pair@10: 1 2"]);
    }
}

/// The two assignments of the same events are decided at different times. The earlier one
/// provides the result.
#[test]
fn equal_events_have_one_provisional_result() {
    let rules = "
rules:
  - first_match:
      - id: first
        events: [{ as: a, kind: x }, { as: b, kind: z }]
        time: [{ from: a, to: b, max: 30m }]
        emit: { kind: first, entity: a }
      - id: pair
        events:
          - { as: a, kind: x }
          - { as: b, kind: x }
          - { as: c, kind: y, count: 0 }
        relate: [{ same: entity, of: [a, b] }]
        time:
          - { from: a, to: b, min: -5m, max: 5m }
          - { from: b, to: c, max: 10m }
        emit: { kind: pair, entity: a }
";
    let run = |rules: &str, as_of| run_in("{}", rules, &["1 0 x s", "2 2 x s"], as_of);
    assert!(provisional(&run(rules, 9)).is_empty());
    assert_eq!(
        provisional(&run(rules, 11)),
        ["pair at s@32, until 32: 2 1"]
    );
    assert_eq!(pending(&run(rules, 11)), ["pair@32: 2 1"]);
    let marked = rules.replace("- id: pair", "- id: pair\n        provisional: true");
    for as_of in [5, 11, 12] {
        let report = run(&marked, as_of);
        assert_eq!(
            provisional(&report),
            ["pair at s@32, until 32: 2 1"],
            "{as_of}"
        );
        assert_eq!(pending(&report), ["pair@32: 2 1"], "{as_of}");
    }
    let (_, pair) = marked.split_once("      - id: pair").unwrap();
    let alone = format!("rules:\n      - id: pair{pair}");
    let report = run(&alone, 11);
    assert_eq!(found(&report), ["s@10: 2 1"]);
    assert!(provisional(&report).is_empty(), "the events have a result");
    let created = run(rules, 40);
    assert_eq!(created.created().len(), 1);
    assert_eq!(
        created.created()[0].event(),
        run(rules, 11).provisional()[0].event()
    );
}

/// For each job, the first rule is expected that has a result alone, at the time of the
/// evaluation or, with `provisional`, after the last time limit.
#[test]
fn provisional_results_agree_with_separate_rules() {
    let mut seed: u64 = 29;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let group = job_rules(true, ", at: j");
    let marked = group.replace("- id: quiet", "- id: quiet\n        provisional: true");
    let of_rules: Vec<(&str, String)> = rules_ids()
        .into_iter()
        .map(|id| {
            let mut items = group.split("      - id: ").skip(1);
            let rule = items.find(|item| item.starts_with(id)).unwrap();
            (id, format!("rules:\n      - id: {rule}"))
        })
        .collect();
    let mut counts: BTreeMap<(bool, String), usize> = BTreeMap::new();
    let mut replaced = 0;
    for _ in 0..60 {
        let lines = random_jobs(&mut random);
        for as_of in [2, 5, 8, 11, 14] {
            let known = lines.iter().map(String::as_str);
            let known: Vec<&str> = known
                .filter(|line| event(line).at() <= minute(as_of))
                .collect();
            let last = run_in(JOB_TOPOLOGY, &group, &known, 100);
            for (rules, is_marked) in [(&group, false), (&marked, true)] {
                let report = run_in(JOB_TOPOLOGY, rules, &known, as_of);
                let created: BTreeSet<&String> = report
                    .created()
                    .iter()
                    .map(|one| &one.events()["j"][0])
                    .collect();
                let mut expected: BTreeMap<String, (&str, BTreeSet<_>)> = BTreeMap::new();
                for (id, rule) in &of_rules {
                    let end = if is_marked && *id == "quiet" {
                        100
                    } else {
                        as_of
                    };
                    let mut of_rule: BTreeMap<String, BTreeSet<_>> = BTreeMap::new();
                    for one in run_in(JOB_TOPOLOGY, rule, &known, end).created() {
                        let job = one.events()["j"][0].clone();
                        of_rule.entry(job).or_default().insert(one.events().clone());
                    }
                    for (job, of) in of_rule {
                        if !created.contains(&job) {
                            expected.entry(job).or_insert((id, of));
                        }
                    }
                }
                let mut listed: BTreeMap<String, (&str, BTreeSet<_>)> = BTreeMap::new();
                for one in report.provisional() {
                    let job = one.events()["j"][0].clone();
                    let (rule, of) = listed.entry(job).or_insert((one.rule(), BTreeSet::new()));
                    assert_eq!(*rule, one.rule());
                    assert!(of.insert(one.events().clone()));
                    assert!(one.until() > minute(as_of));
                    *counts
                        .entry((is_marked, one.rule().to_owned()))
                        .or_default() += 1;
                    let mut results = last.created().iter();
                    let result = results.find(|result| result.event() == one.event());
                    if is_marked {
                        assert_eq!(result.map(Finding::decided_at), Some(one.until()));
                    } else if result.is_none() {
                        replaced += 1;
                    }
                }
                assert_eq!(listed, expected, "{as_of}, {is_marked}: {known:?}");
                if is_marked {
                    let missing = last.created().len() - report.created().len();
                    assert_eq!(report.provisional().len(), missing);
                }
            }
        }
    }
    assert!(replaced > 20, "{replaced}");
    let listed: Vec<(bool, &str)> = counts
        .keys()
        .map(|(is_marked, rule)| (*is_marked, rule.as_str()))
        .collect();
    let without = [(false, "large"), (false, "other")];
    let with = [(true, "large"), (true, "other"), (true, "quiet")];
    assert_eq!(listed, [&without[..], &with[..]].concat());
    assert!(counts.values().all(|&count| count > 5), "{counts:?}");
}

#[test]
fn provisional_results_are_sorted_by_the_time_of_the_decision() {
    let rule = |id: &str, max: &str| {
        format!(
            "
  - id: {id}
    provisional: true
    events: [{{ as: a, kind: a }}, {{ as: b, kind: b, count: 0 }}]
    time: [{{ from: a, to: b, max: {max} }}]
    emit: {{ kind: {id}, entity: a, at: a }}"
        )
    };
    let rules = [
        rule("first", "9m"),
        rule("second", "3m"),
        rule("third", "6m"),
    ];
    let rules = format!("rules:{}", rules.concat());
    assert_eq!(
        provisional(&run_in("{}", &rules, &["1 0 a x"], 1)),
        [
            "second at x@0, until 3: 1",
            "third at x@0, until 6: 1",
            "first at x@0, until 9: 1"
        ]
    );
}

/// All parts of a report that do not describe the rule set.
fn parts(report: &Report) -> String {
    format!(
        "{:?}",
        (
            (report.incidents(), report.created(), report.provisional()),
            (report.pending(), report.excluded(), report.unexplained()),
            (report.ignored(), report.skipped(), report.warnings()),
        )
    )
}

#[test]
fn a_disabled_rule_has_no_effect_on_other_results() {
    let topology = "{ origins: [x0], links: [[x0, feeds, x1], [x1, feeds, x2]] }";
    let first = [
        "{ id: p, provisional: true, KEY events: [{ as: a, kind: a }, { as: b, kind: b, count: 0 }], \
         relate: [{ same: entity, of: [a, b] }], time: [{ from: a, to: b, max: 9m }], \
         emit: { kind: m, entity: a } }",
        "{ id: q, KEY events: [{ as: a, kind: a, value: { v: { gte: 1 } } }], emit: { kind: n, entity: a } }",
        "{ id: r, KEY events: [{ as: a, kind: a }], emit: { kind: m, entity: a } }",
    ];
    let single = [
        "{ id: a-late, KEY events: [{ as: m, kind: m }, { as: n, kind: n, count: 0 }], \
         relate: [{ same: entity, of: [m, n] }], time: [{ from: m, to: n, max: 5m }], \
         emit: { kind: s, entity: m } }",
        "{ id: b-many, KEY events: [{ as: s, kinds: [s, b], count: { gte: 2 }, span: 9m }], \
         emit: { kind: n2, entity: s } }",
        "{ id: c-cause, KEY events: [{ as: c, kind: b, silent: allowed }, { as: m, kind: m }], \
         relate: [{ cut_off: feeds, from: c, to: m }], time: [{ from: c, to: m, max: 9m }], cause: c }",
        "{ id: d-cause, KEY events: [{ as: c, kind: b }, { as: e, kinds: [a, s], count: { gte: 1 } }], \
         relate: [{ same: entity, of: [c, e] }], time: [{ from: c, to: e, max: 9m }], cause: c }",
    ];
    // `changed` is the position of the rule that is disabled, or removed if `key` is `None`.
    let rules = |changed: usize, key: Option<&str>| {
        let line = |(number, rule): (usize, &str)| match (number == changed, key) {
            (true, None) => None,
            (true, Some(key)) => Some(rule.replace("KEY", key)),
            (false, _) => Some(rule.replace("KEY", "")),
        };
        let first: Vec<String> = first.into_iter().enumerate().filter_map(line).collect();
        let single = (3..).zip(single).filter_map(line);
        let single: Vec<String> = single.map(|rule| format!("  - {rule}\n")).collect();
        format!(
            "exceptions: [{{ entities: [x2], values: {{ v: [2] }}, reason: known }}]\n\
             rules:\n  - first_match:\n      - {}\n{}",
            first.join("\n      - "),
            single.concat()
        )
    };
    let mut seed: u64 = 17;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut different = [0; 7];
    for _ in 0..60 {
        let lines: Vec<String> = (0..10)
            .map(|i| {
                let kind = ["a", "a", "b"][random(3) as usize];
                let (at, entity, value) = (random(30), random(3), random(3));
                format!("e{i} {at} {kind} x{entity} v={value}")
            })
            .collect();
        let events: Vec<&str> = lines.iter().map(String::as_str).collect();
        for (changed, different) in different.iter_mut().enumerate() {
            let run = |key| run_in(topology, &rules(changed, key), &events, 32);
            let disabled = run(Some("enabled: false,"));
            assert_eq!(parts(&disabled), parts(&run(None)), "{changed} {events:?}");
            assert_eq!(disabled.disabled().len(), 1);
            let enabled = run(Some("enabled: true,"));
            assert_eq!(parts(&enabled), parts(&run(Some(""))));
            assert!(enabled.disabled().is_empty());
            *different += usize::from(parts(&enabled) != parts(&disabled));
        }
    }
    assert!(different.iter().all(|&count| count > 5), "{different:?}");
}

#[test]
fn a_topology_is_checked_for_disabled_rules() {
    let rules = "
rules:
  - id: r
    enabled: false
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    relate: [{ linked: feeds, from: a, to: b }]
    time: [{ from: a, to: b, max: 1m }]
    cause: a
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let errors = Correlator::new(rules, Topology::default()).unwrap_err();
    assert!(errors.to_string().contains("`feeds`"), "{errors}");
}

/// The period from minute 10 to minute 20.
const VALID: &str = "valid: { from: 1970-01-01T00:10:00Z, until: 1970-01-01T00:20:00Z }";

#[test]
fn the_period_of_a_rule_includes_the_start_and_excludes_the_end() {
    let emit = "events: [{ as: a, kind: k }], emit: { kind: o, entity: a } }";
    let events = ["a 9 k x", "b 10 k x", "c 19 k x", "d 20 k x"];
    for (valid, expected) in [
        (VALID, &["x@10: b", "x@19: c"][..]),
        ("valid: { from: 1970-01-01T00:20:00Z }", &["x@20: d"]),
        ("valid: { until: 1970-01-01T00:10:00Z }", &["x@9: a"]),
    ] {
        let rules = format!("rules: [{{ id: r, {valid}, {emit}]");
        for as_of in [20, 5000] {
            let report = run_in("{}", &rules, &events, as_of);
            assert_eq!(found(&report), expected, "{valid}");
        }
    }
}

/// The period applies to the entry in `entity`. Other entries can select events outside of it.
#[test]
fn the_period_applies_to_the_entry_of_the_entity() {
    let count = format!(
        "rules: [{{ id: r, {VALID}, events: [{{ as: a, kind: k, count: {{ gte: 2 }}, span: 9m }}], \
         emit: {{ kind: o, entity: a }} }}]"
    );
    let report = run_in("{}", &count, &["a 9 k x", "b 10 k x"], 60);
    assert_eq!(found(&report), [""; 0]);
    let events = ["a 9 k x", "b 10 k x", "c 11 k x", "d 20 k x"];
    assert_eq!(found(&run_in("{}", &count, &events, 60)), ["x@11: b c"]);

    let absent = format!(
        "rules: [{{ id: r, {VALID}, events: [{{ as: s, kind: start }}, {{ as: e, kind: end, count: 0 }}], \
         time: [{{ from: s, to: e, max: 5m }}], emit: {{ kind: o, entity: s }} }}]"
    );
    let events = ["s 19 start x", "e 21 end x", "t 20 start y"];
    assert_eq!(found(&run_in("{}", &absent, &events, 60)), [""; 0]);
    let report = run_in("{}", &absent, &["s 19 start x", "t 20 start y"], 20);
    let pending: Vec<_> = report.pending().iter().map(|one| one.events()).collect();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["s"], ["s"]);
}

/// The previous rule waits for the absence until minute 35, but only for events of its period.
#[test]
fn the_next_rule_applies_outside_of_the_period() {
    let rules = format!(
        "
rules:
  - first_match:
      - id: first
        {VALID}
        provisional: true
        events: [{{ as: s, kind: start }}, {{ as: e, kind: end, count: 0 }}]
        time: [{{ from: s, to: e, max: 15m }}]
        emit: {{ kind: open, entity: s }}
      - {{ id: second, events: [{{ as: s, kind: start }}], emit: {{ kind: other, entity: s }} }}
"
    );
    let events = ["s 9 start x", "t 10 start y", "u 20 start z"];
    let report = run_in("{}", &rules, &events, 20);
    let created: Vec<&str> = report
        .created()
        .iter()
        .map(|one| one.event().id())
        .collect();
    assert_eq!(created, ["second#s", "second#u"]);
    assert_eq!(provisional(&report), ["first at y@25, until 25: t"]);
}

/// An event at the entity prevents a cause without an event, also outside of the period.
#[test]
fn the_period_of_a_cause_without_an_event_refers_to_the_first_explained_event() {
    let topology = "{ origins: [noc], links: [[noc, feeds, a]] }";
    let rules = format!(
        "
rules:
  - id: down
    {VALID}
    events:
      - {{ as: d, kind: device_down, silent: allowed }}
      - {{ as: u, kind: unreachable, count: {{ gte: 1 }} }}
    relate: [{{ cut_off: feeds, from: d, to: u }}]
    time: [{{ from: d, to: u, max: 5m }}]
    cause: d
"
    );
    let explained = |events: &[&str]| {
        let report = run_in(topology, &rules, events, 60);
        let incidents = report.incidents().iter();
        let causes = incidents.flat_map(Incident::causes);
        let causes = causes.map(|cause| (cause.at(), cause.events().to_vec()));
        causes.collect::<Vec<_>>()
    };
    let silent = |ids: &[&str]| vec![(None, ids.iter().map(|&id| id.to_owned()).collect())];
    assert_eq!(explained(&["u 9 unreachable a", "v 11 unreachable a"]), []);
    assert_eq!(
        explained(&["u 10 unreachable a", "v 12 unreachable a"]),
        silent(&["u", "v"])
    );
    assert_eq!(
        explained(&["u 19 unreachable a", "v 21 unreachable a"]),
        silent(&["u", "v"])
    );
    assert_eq!(explained(&["u 20 unreachable a"]), []);
    assert_eq!(explained(&["d 9 device_down a", "u 11 unreachable a"]), []);
    let events = ["d 19 device_down a", "u 21 unreachable a"];
    assert_eq!(
        explained(&events),
        [(Some(minute(19)), vec!["u".to_owned()])]
    );
}

#[test]
fn events_outside_of_the_period_have_no_warning() {
    let rules = |valid: &str| {
        format!(
            "rules: [{{ id: r, {valid} events: [{{ as: a, kind: k, value: {{ v: {{ gt: 1 }} }} }}], \
             emit: {{ kind: o, entity: a }} }}]"
        )
    };
    let events = ["a 9 k x v=high", "b 10 k x v=2"];
    let warnings = |valid| run_in("{}", &rules(valid), &events, 60).warnings().len();
    assert_eq!(warnings(""), 1);
    assert_eq!(warnings(&format!("{VALID},")), 0);
}

/// The ids of the created events.
fn created_ids(report: &Report) -> Vec<&str> {
    let created = report.created().iter();
    created.map(|one| one.event().id()).collect()
}

#[test]
fn an_event_is_used_once() {
    let rules = |start: &str, end: &str| {
        format!(
            "
rules:
  - id: run
    events: [{{ as: s, kind: started{start} }}, {{ as: e, kind: completed{end} }}]
    relate: [{{ same: entity, of: [s, e] }}]
    time: [{{ from: s, to: e, max: 1h }}]
    emit: {{ kind: job_run, entity: s }}
"
        )
    };
    let once = ", once: true";
    let run = |rules: String, events: &[&str]| {
        let report = run_in("{}", &rules, events, 200);
        created_ids(&report).join(" ")
    };
    let events = ["a 0 started x", "b 1 started x", "c 2 completed x"];
    assert_eq!(run(rules("", ""), &events), "run#a+c run#b+c");
    assert_eq!(run(rules("", ", once: false"), &events), "run#a+c run#b+c");
    assert_eq!(run(rules("", once), &events), "run#b+c");
    assert_eq!(run(rules(once, ""), &events), "run#b+c run#a+c");

    let events = [
        "a 0 started x",
        "b 1 started x",
        "c 2 completed x",
        "d 3 completed x",
        "e 4 completed x",
        "f 4 completed y",
    ];
    assert_eq!(run(rules("", once), &events), "run#b+c run#b+d run#b+e");
    assert_eq!(run(rules(once, ""), &events), "run#b+c run#a+c");
    assert_eq!(run(rules(once, once), &events), "run#b+c run#a+d");

    let equal_times = [
        "b 0 started x",
        "d 2 started x",
        "c 1 completed x",
        "a 3 completed x",
    ];
    let equal = rules(once, once).replace("max: 1h", "min: -1h, max: 1h");
    assert_eq!(run(equal, &equal_times), "run#b+c run#d+a");
    let same_time = ["b 0 started x", "a 0 started x", "c 2 completed x"];
    assert_eq!(run(rules("", once), &same_time), "run#a+c");
}

/// `late` is decided at minute 12, and `c` is part of the match that is decided first.
#[test]
fn the_match_that_is_decided_first_has_priority() {
    let rules = "
rules:
  - id: r
    events:
      - { as: a, kind: a }
      - { as: b, kind: b, once: true }
      - { as: n, kind: n, count: 0 }
    time: [{ from: a, to: b, max: 9m }, { from: a, to: n, max: 9m }]
    emit: { kind: o, entity: a }
";
    let events = ["early 0 a x", "late 3 a x", "c 4 b x"];
    let created = |events: &[&str], as_of| {
        let report = run_in("{}", rules, events, as_of);
        let created = created_ids(&report).join(" ");
        (created, report.pending().len())
    };
    assert_eq!(created(&events, 8), (String::new(), 2));
    assert_eq!(created(&events, 9), ("r#early+c".to_owned(), 0));
    assert_eq!(created(&events, 60), ("r#early+c".to_owned(), 0));
    let events = ["early 0 a x", "late 3 a x", "c 4 b x", "n 5 n x"];
    assert_eq!(created(&events, 60), (String::new(), 0));
    let events = ["early 0 a x", "late 3 a x", "c 4 b x", "n 2 n x"];
    assert_eq!(created(&events, 60), ("r#late+c".to_owned(), 0));
}

/// Compares the rules with a selection from all matches, at each time of the evaluation.
#[test]
fn once_agrees_with_a_selection_of_all_matches() {
    let rules = |a: &str, b: &str| {
        format!(
            "
rules:
  - id: r
    events:
      - {{ as: a, kind: a{a} }}
      - {{ as: b, kind: b{b} }}
      - {{ as: n, kind: n, count: 0 }}
    relate: [{{ same: entity, of: [a, b, n] }}]
    time: [{{ from: a, to: b, min: -5m, max: 5m }}, {{ from: b, to: n, max: 3m }}]
    emit: {{ kind: o, entity: a }}
"
        )
    };
    let mut seed: u64 = 23;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut counts = [0; 2];
    for _ in 0..80 {
        let mut events: Vec<(i64, String)> = (0..12)
            .map(|i| {
                let kind = ["a", "a", "a", "b", "b", "b", "n"][random(7) as usize];
                let (at, entity) = (random(20) as i64, random(2));
                (at, format!("e{i:02} {at} {kind} x{entity}"))
            })
            .collect();
        events.sort();
        for (once_a, once_b) in [(false, true), (true, false), (true, true)] {
            let key = |is_once: bool| if is_once { ", once: true" } else { "" };
            let mut earlier: Vec<String> = Vec::new();
            for as_of in (0..30).step_by(3) {
                let known = events.iter().filter(|(at, _)| *at <= as_of);
                let known: Vec<&str> = known.map(|(_, line)| line.as_str()).collect();
                let all = run_in("{}", &rules("", ""), &known, as_of);
                let mut all: Vec<_> = all
                    .created()
                    .iter()
                    .map(|one| {
                        let of = |name: &str| {
                            let id = one.events()[name][0].clone();
                            let line = known.iter().find(|line| line.starts_with(&id)).unwrap();
                            (event(line).at(), id)
                        };
                        let (a, b) = (of("a"), of("b"));
                        let between = (a.0.as_millis() - b.0.as_millis()).abs();
                        (one.decided_at(), between, a, b)
                    })
                    .collect();
                all.sort();
                let (mut used_a, mut used_b) = (BTreeSet::new(), BTreeSet::new());
                let mut expected: Vec<String> = Vec::new();
                for (_, _, a, b) in &all {
                    if (once_a && used_a.contains(a)) || (once_b && used_b.contains(b)) {
                        continue;
                    }
                    used_a.insert(a);
                    used_b.insert(b);
                    expected.push(format!("r#{}+{}", a.1, b.1));
                }
                let found = run_in("{}", &rules(key(once_a), key(once_b)), &known, as_of);
                assert_eq!(created_ids(&found), expected, "{as_of} {known:?}");
                assert!(expected.starts_with(&earlier), "{as_of} {known:?}");
                counts[0] += expected.len();
                counts[1] += all.len() - expected.len();
                earlier = expected;
            }
        }
    }
    assert!(counts.iter().all(|&count| count > 300), "{counts:?}");
}

/// Later events extend the counts, which must not change the priority of the matches.
#[test]
fn later_evaluations_keep_the_results_with_once() {
    let rules = "
rules:
  - first_match:
      - id: first
        provisional: true
        events:
          - { as: a, kind: a }
          - { as: b, kind: b, once: true }
          - { as: c, kind: c, count: { gte: 1 } }
        relate: [{ same: entity, of: [a, b] }]
        time: [{ from: a, to: b, max: 6m }, { from: b, to: c, min: -4m, max: 6m }]
        emit: { kind: m, entity: a, at: a }
      - id: second
        events: [{ as: a, kind: a, once: true }, { as: b, kinds: [b, c], once: true }]
        time: [{ from: a, to: b, max: 4m }]
        emit: { kind: n, entity: a }
  - id: third
    events: [{ as: m, kinds: [m, n], once: true }, { as: d, kind: d }]
    time: [{ from: m, to: d, min: -6m, max: 6m }]
    emit: { kind: p, entity: d, at: d }
";
    let mut seed: u64 = 29;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..60 {
        let lines: Vec<String> = (0..12)
            .map(|i| {
                let kind = ["a", "a", "b", "b", "c", "c", "d"][random(7) as usize];
                format!("e{i} {} {kind} x{}", random(18), random(2))
            })
            .collect();
        let mut earlier: BTreeSet<(String, Timestamp)> = BTreeSet::new();
        for as_of in 0..36 {
            let known = lines.iter().map(String::as_str);
            let known: Vec<&str> = known
                .filter(|line| event(line).at() <= minute(as_of))
                .collect();
            let report = run_in("{}", rules, &known, as_of);
            let mut used = BTreeSet::new();
            let provisional = report.provisional().iter();
            let created = report.created().iter();
            let all = created
                .map(|one| (one.rule(), one.events()))
                .chain(provisional.map(|one| (one.rule(), one.events())));
            for (rule, events) in all {
                for name in match rule {
                    "first" => &["b"][..],
                    "second" => &["a", "b"],
                    _ => &["m"],
                } {
                    let key = (rule.to_owned(), *name, events[*name].clone());
                    assert!(used.insert(key), "{as_of} {rule} {known:?}");
                }
            }
            let created = report.created().iter().map(Finding::event);
            let created: BTreeSet<_> = created
                .map(|event| (event.id().to_owned(), event.at()))
                .collect();
            let lost: Vec<_> = earlier.difference(&created).collect();
            assert!(lost.is_empty(), "{as_of}: {lost:?} in {lines:?}");
            earlier = created;
        }
        for (id, _) in earlier {
            let (rule, _) = id.split_once('#').unwrap();
            *kinds.entry(rule.to_owned()).or_default() += 1;
        }
    }
    assert!(
        kinds.len() == 3 && kinds.values().all(|&count| count > 20),
        "{kinds:?}"
    );
}

/// Without further events, the match that is decided first has a result. The other match remains
/// pending, because a later event can prevent the first one.
#[test]
fn only_one_provisional_result_contains_the_event() {
    let rules = |provisional: &str| {
        format!(
            "
rules:
  - id: r
    provisional: {provisional}
    events:
      - {{ as: a, kind: a }}
      - {{ as: b, kind: b, once: true }}
      - {{ as: n, kind: n, count: 0 }}
    relate: [{{ same: entity, of: [a, n] }}]
    time: [{{ from: a, to: b, max: 9m }}, {{ from: a, to: n, max: 9m }}]
    emit: {{ kind: o, entity: a }}
"
        )
    };
    let events = ["s 0 a x", "t 3 a y", "c 4 b x"];
    let report = run_in("{}", &rules("true"), &events, 5);
    assert_eq!(provisional(&report), ["r at x@9, until 9: s c"]);
    assert_eq!(report.pending().len(), 2);
    let report = run_in("{}", &rules("true"), &events, 9);
    assert_eq!((provisional(&report).len(), report.pending().len()), (0, 0));
    assert!(
        run_in("{}", &rules("false"), &events, 5)
            .provisional()
            .is_empty()
    );
}

/// An excluded result uses the event. A match without a result does not prevent the next rule.
#[test]
fn once_with_exceptions_and_first_match() {
    let excluded_by = |entity: &str| {
        format!(
            "
exceptions: [{{ entities: [{entity}], reason: test }}]
rules:
  - first_match:
      - id: first
        events: [{{ as: a, kind: a }}, {{ as: b, kind: b, once: true }}]
        time: [{{ from: a, to: b, max: 9m }}]
        emit: {{ kind: o, entity: a }}
      - {{ id: second, events: [{{ as: a, kind: a }}], emit: {{ kind: p, entity: a }} }}
"
        )
    };
    let events = ["s 0 a x", "t 1 a y", "c 2 b z"];
    let report = run_in("{}", &excluded_by("none"), &events, 60);
    assert_eq!(created_ids(&report), ["first#t+c", "second#s"]);
    let report = run_in("{}", &excluded_by("y"), &events, 60);
    assert_eq!(created_ids(&report), ["second#s"]);
    assert_eq!(excluded(&report), ["first at y@1: t c (test)"]);
}

#[test]
fn an_effect_is_used_for_one_cause() {
    let rules = |once: &str| {
        format!(
            "
rules:
  - id: r
    events: [{{ as: c, kind: peak }}, {{ as: e, kind: slow{once} }}]
    time: [{{ from: c, to: e, max: 9m }}]
    cause: c
"
        )
    };
    let events = ["p 0 peak x", "q 3 peak y", "e 4 slow z"];
    let links = |once: &str, as_of| -> Vec<String> {
        let report = run_in("{}", &rules(once), &events, as_of);
        let links = report.incidents().iter().flat_map(Incident::links);
        links
            .map(|link| format!("{} {}", link.cause(), link.effect()))
            .collect()
    };
    assert_eq!(links("", 60), ["p e", "q e"]);
    assert_eq!(links(", once: true", 4), ["q e"]);
    assert_eq!(links(", once: true", 60), ["q e"]);
}

/// The matches of both starts are decided at minute 7.
#[test]
fn the_provisional_result_has_the_shortest_time_between_its_events() {
    let rules = "
rules:
  - id: r
    provisional: true
    events:
      - { as: a, kind: a }
      - { as: b, kind: b, once: true }
      - { as: n, kind: n, count: 0 }
    time: [{ from: a, to: b, max: 9m }, { from: b, to: n, max: 5m }]
    emit: { kind: o, entity: a }
";
    let events = ["s 0 a x", "t 1 a y", "c 2 b z"];
    let report = run_in("{}", rules, &events, 3);
    assert_eq!(provisional(&report), ["r at y@7, until 7: t c"]);
    assert_eq!(report.pending().len(), 2);
    let report = run_in("{}", rules, &events, 7);
    assert_eq!(created_ids(&report), ["r#t+c"]);
}

/// `m` occurs before both starts. The time between the events of a match does not include it.
#[test]
fn counted_events_do_not_change_the_priority() {
    let rules = "
rules:
  - id: r
    events:
      - { as: a, kind: a }
      - { as: b, kind: b, once: true }
      - { as: m, kind: m, count: { gte: 1 } }
    time: [{ from: a, to: b, max: 9m }, { from: m, to: b, max: 9m }]
    emit: { kind: o, entity: a }
";
    let events = ["m 0 m z", "s 1 a x", "t 2 a y", "c 3 b z"];
    let report = run_in("{}", rules, &events, 60);
    assert_eq!(created_ids(&report), ["r#t+c"]);
}

/// The match with `p` is decided at minute 5 and uses `e`, so that the match with `q`, which
/// would be decided at minute 8, is no longer pending.
#[test]
fn a_cause_is_not_pending_if_its_effect_is_used() {
    let rules = "
rules:
  - id: r
    events:
      - { as: c, kind: peak }
      - { as: e, kind: slow, once: true }
      - { as: n, kind: n, count: 0 }
    time: [{ from: c, to: e, max: 5m }, { from: c, to: n, max: 5m }]
    cause: c
";
    let events = ["p 0 peak x", "q 3 peak y", "e 4 slow z"];
    let pending = |as_of| run_in("{}", rules, &events, as_of).pending().len();
    assert_eq!([4, 6, 60].map(pending), [2, 0, 0]);
}

const PLANT: &str = "
links:
  - [small, feeds, s1]
  - [small, feeds, s2]
  - [small, feeds, s3]
  - [large, feeds, l1]
  - [large, feeds, l2]
  - [large, feeds, l3]
  - [large, feeds, l4]
  - [large, feeds, l5]
  - [l1, feeds, m1]
  - [l1, feeds, m2]
  - [l1, feeds, m3]
  - [m1, feeds, l1]
groups:
  line:
    a: [s1, s2, s3, l1]
    b: [l1, l2]
";

#[test]
fn a_minimum_percentage_refers_to_all_related_entities() {
    let stops = |count: &str, relation: &str| {
        format!(
            "
rules:
  - id: stops
    events: [{{ as: d, kind: drop }}, {{ as: s, kind: stop, count: {count} }}]
    relate: [{relation}]
    time: [{{ from: d, to: s, max: 10m }}]
    emit: {{ kind: stopped, entity: d }}
"
        )
    };
    let linked = |percent: u32| {
        let relation = format!("{{ linked: feeds, from: d, to: s, min_percent: {percent} }}");
        stops("{ gte: 1 }", &relation)
    };
    let group = |percent: u32| {
        let relation = format!("{{ same: {{ group: line }}, of: [d, s], min_percent: {percent} }}");
        stops("{ gte: 1 }", &relation)
    };
    let two = ["d 0 drop small", "a 1 stop s1", "b 4 stop s2"];
    let cases: [(&str, String, &[&str], &[&str]); 14] = [
        ("67 percent of 3 are 3", linked(67), &two, &[]),
        (
            "66 percent of 3 are 2",
            linked(66),
            &two,
            &["small@4: d a b"],
        ),
        (
            "33 percent of 3 are 1",
            linked(33),
            &two,
            &["small@1: d a b"],
        ),
        (
            "an entity is counted once",
            linked(34),
            &["d 0 drop small", "a 1 stop s1", "b 2 stop s1"],
            &[],
        ),
        (
            "events outside the time limit",
            linked(50),
            &["d 0 drop small", "a 1 stop s1", "b 11 stop s2"],
            &[],
        ),
        (
            "each cause has its own total",
            linked(40),
            &[
                "d 0 drop small",
                "e 0 drop large",
                "a 1 stop s1",
                "b 2 stop s2",
                "c 3 stop l1",
            ],
            &["small@2: d a b"],
        ),
        (
            "the count is a separate condition",
            stops(
                "{ gte: 3, distinct: entity }",
                "{ linked: feeds, from: d, to: s, min_percent: 50 }",
            ),
            &two,
            &[],
        ),
        (
            "several links",
            stops(
                "{ gte: 1 }",
                "{ linked: feeds, from: d, to: s, hops: 2, min_percent: 50 }",
            ),
            &[
                "d 0 drop large",
                "a 1 stop l1",
                "b 2 stop m1",
                "c 3 stop m2",
            ],
            &[],
        ),
        (
            "several links with enough entities",
            stops(
                "{ gte: 1 }",
                "{ linked: feeds, from: d, to: s, hops: 2, min_percent: 37 }",
            ),
            &[
                "d 0 drop large",
                "a 1 stop l1",
                "b 2 stop m1",
                "c 3 stop m2",
            ],
            &["large@3: d a b c"],
        ),
        (
            "the counted entities are at the start of the links",
            stops(
                "{ gte: 1 }",
                "{ linked: feeds, from: s, to: d, min_percent: 100 }",
            ),
            &["d 0 drop l1", "a 1 stop large"],
            &[],
        ),
        (
            "the counted entities at the start of the links are complete",
            stops(
                "{ gte: 1 }",
                "{ linked: feeds, from: s, to: d, min_percent: 100 }",
            ),
            &["d 0 drop l1", "a 1 stop large", "b 2 stop m1"],
            &["l1@2: d a b"],
        ),
        (
            "members of the group",
            group(50),
            &["d 0 drop s1", "a 1 stop s2"],
            &[],
        ),
        (
            "members of the group with the entity of the other event",
            group(50),
            &["d 0 drop s1", "a 1 stop s2", "b 3 stop s1"],
            &["s1@3: d a b"],
        ),
        (
            "each group has its own total",
            group(50),
            &["d 0 drop l1", "a 1 stop l2", "b 2 stop s1"],
            &["l1@1: d a"],
        ),
    ];
    for (case, rules, events, expected) in cases {
        let report = run_in(PLANT, &rules, events, 100);
        assert_eq!(found(&report), expected, "{case}");
    }
}

#[test]
fn a_minimum_percentage_applies_to_each_time_span_and_group() {
    let rules = |more: &str| {
        format!(
            "
{more}
rules:
  - id: hot-line
    events: [{{ as: h, kind: hot, count: {{ gte: 2 }}, span: 5m }}]
    relate: [{{ same: {{ group: line }}, of: [h], min_percent: 75 }}]
    emit: {{ kind: line_hot, entity: h }}
"
        )
    };
    let late = ["a 0 hot s1", "b 2 hot s2", "c 6 hot s3", "d 9 hot l1"];
    let all = ["a 0 hot s1", "b 2 hot s2", "c 4 hot s3", "d 9 hot l1"];
    let other = ["a 0 hot l1", "b 2 hot l2"];
    assert_eq!(run_in(PLANT, &rules(""), &late, 100).created().len(), 0);
    assert_eq!(run_in(PLANT, &rules(""), &all, 100).created().len(), 1);
    assert_eq!(run_in(PLANT, &rules(""), &other, 100).created().len(), 1);
    let ignored = rules("ignore: [{ same: { group: line }, values: [b] }]");
    assert_eq!(run_in(PLANT, &ignored, &other, 100).created().len(), 0);
}

/// Compares random events with a direct calculation of the percentage.
#[test]
fn random_percentages_are_equal_to_a_direct_calculation() {
    let entities = [
        "small", "large", "s1", "s2", "s3", "l1", "l2", "l3", "l4", "l5", "m1", "m2", "m3",
    ];
    let topology = Topology::from_yaml(PLANT).unwrap();
    let mut seed: u64 = 7;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    let (mut matched, mut not_matched) = (0, 0);
    for _ in 0..1500 {
        let (percent, hops) = (1 + random(100), 1 + random(2));
        let is_from = random(2) == 0;
        let (from, to) = if is_from { ("d", "s") } else { ("s", "d") };
        let rules = format!(
            "
rules:
  - id: r
    events: [{{ as: d, kind: drop, silent: allowed }}, {{ as: s, kind: stop, count: {{ gte: 1 }} }}]
    relate: [{{ linked: feeds, from: {from}, to: {to}, hops: {hops}, min_percent: {percent} }}]
    time: [{{ from: d, to: s, max: 10m }}]
    cause: d
"
        );
        let mut events = vec![format!("d 0 drop {}", entities[random(13)])];
        events.extend((0..random(9)).map(|i| {
            let entity = entities[random(13)];
            format!("s{i} {} stop {entity}", random(12))
        }));
        let lines: Vec<&str> = events.iter().map(String::as_str).collect();
        let report = run_in(PLANT, &rules, &lines, 100);

        let read: Vec<Event> = lines.iter().map(|line| event(line)).collect();
        let cause = read[0].entity();
        let related: BTreeSet<&str> = entities
            .into_iter()
            .filter(|&other| {
                let (from, to) = if is_from {
                    (cause, other)
                } else {
                    (other, cause)
                };
                topology.linked(from, "feeds", hops as u32).contains(&to)
            })
            .collect();
        let explained: Vec<&Event> = read[1..]
            .iter()
            .filter(|event| event.at() <= minute(10) && related.contains(event.entity()))
            .collect();
        let stopped: BTreeSet<&str> = explained.iter().map(|event| event.entity()).collect();
        let is_match = !stopped.is_empty() && stopped.len() * 100 >= percent * related.len();
        let mut expected: Vec<&str> = explained.iter().map(|event| event.id()).collect();
        expected.sort_unstable();
        let links = report.incidents().iter().flat_map(Incident::links);
        let mut effects: Vec<&str> = links
            .filter(|link| link.cause() == "d")
            .map(|link| link.effect())
            .collect();
        effects.sort_unstable();
        effects.dedup();
        assert_eq!(
            effects,
            if is_match { expected } else { Vec::new() },
            "{rules}{lines:?}"
        );
        if is_match {
            matched += 1;
        } else {
            not_matched += 1;
        }
    }
    assert!(
        matched > 150 && not_matched > 150,
        "{matched} {not_matched}"
    );
}

#[test]
fn a_cause_without_an_event_requires_the_percentage() {
    let rules = "
rules:
  - id: r
    events: [{ as: d, kind: drop, silent: allowed }, { as: s, kind: stop, count: { gte: 1 } }]
    relate: [{ linked: feeds, from: d, to: s, min_percent: 60 }]
    time: [{ from: d, to: s, max: 10m }]
    cause: d
";
    let events = ["a 1 stop s1", "b 2 stop s2", "c 3 stop l2", "e 4 stop l3"];
    let report = run_in(PLANT, rules, &events, 100);
    let causes: Vec<&str> = report
        .incidents()
        .iter()
        .flat_map(Incident::selected)
        .map(Cause::entity)
        .collect();
    assert_eq!(causes, ["small"]);
}

#[test]
fn the_latest_event_of_all_entries_provides_a_value() {
    let kept = |key: &str| {
        let rules = format!(
            "
rules:
  - id: jams
    events:
      - {{ as: a, kind: start }}
      - {{ as: b, kind: jam, count: {{ gte: 1 }}{key} }}
      - {{ as: c, kind: stop, count: {{ gte: 1 }}{key} }}
    relate: [{{ same: entity, of: [a, b, c] }}]
    time: [{{ from: a, to: b, max: 10m }}, {{ from: a, to: c, max: 10m }}]
    emit: {{ kind: jams, entity: a, keep: [size] }}
"
        );
        let correlator =
            Correlator::new(RuleSet::from_yaml(&rules).unwrap(), Topology::default()).unwrap();
        let sized = |line: &str, size: &str| event(line).with_value("size", size);
        let events = [
            event("s 0 start e"),
            sized("1 1 jam e", "first"),
            sized("2 4 jam e", "last"),
            event("3 5 jam e"),
            sized("4 3 stop e", "other"),
        ];
        let report = correlator.run(events, minute(60)).unwrap();
        report.created()[0].event().value("size").cloned()
    };
    let last = Some(chainette::Value::from("last"));
    assert_eq!(kept(""), last);
    assert_eq!(kept(", max_listed_events: 1"), last);
}
