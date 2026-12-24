#![cfg(feature = "yaml")]

use chainette::{Correlator, Event, EventError, Number, Report, RuleSet, Timestamp, Topology};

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
    let rules = RuleSet::from_yaml(rules).unwrap_or_else(|errors| panic!("{errors}"));
    let topology = Topology::from_yaml(topology).unwrap_or_else(|errors| panic!("{errors}"));
    Correlator::new(rules, topology)
        .unwrap_or_else(|errors| panic!("{errors}"))
        .run(events.iter().map(|line| event(line)), minute(as_of))
        .unwrap_or_else(|errors| panic!("{errors}"))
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
    assert_eq!(at(&[0, 5, 10, 15, 20]), ["x@20: e0 e5 e10 e15 e20"]);
    assert_eq!(
        at(&[0, 1, 2, 30, 50, 51, 52]),
        ["x@2: e0 e1 e2", "x@52: e50 e51 e52"]
    );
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
    assert_eq!(run(rules, &events), ["x@41: s e1 e2 e4 e5"]);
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
    let (ann, robot) = ("x@2: e1 e2", "z@5: e3 e4 e5");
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
    let report = run_in("{}", rules, &["seen#1 0 first x", "e2 1 first y"], 60);
    let ids: Vec<&str> = report
        .created()
        .iter()
        .map(|one| one.event().id())
        .collect();
    assert_eq!(ids, ["seen#2", "seen#3", "seen-again#1", "seen-again#2"]);
    let last: Vec<&str> = report.findings().map(|one| one.event().id()).collect();
    assert_eq!(last, ["seen-again#1", "seen-again#2"]);
    assert_eq!(found(&report)[2..], ["x@0: seen#2", "y@1: seen#3"]);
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
    assert_eq!(errors.as_slice(), [EventError::EmptyName("e3".into())]);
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
