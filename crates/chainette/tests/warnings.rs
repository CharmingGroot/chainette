#![cfg(feature = "yaml")]

use chainette::{Correlator, Event, Number, RuleSet, Timestamp, Topology, WarningKind};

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

    let rule = &rule.replace("kind: b }", "kind: b, value: { size: { gte: 5 } } }");
    let events = [
        "1 0 a x order=7",
        "2 0 b x order=\"7\" size=4",
        "3 0 b x order=7 size=5",
    ];
    assert_warnings(rule, &events, &[]);
    let events = ["1 0 a x order=7", "2 0 b x order=\"7\" size=5"];
    assert_warnings(rule, &events, &expected);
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

/// Returns the warnings and the ids of the created events.
fn run(rules: &str, events: &[&str]) -> (Vec<String>, Vec<String>) {
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let events = events.iter().map(|line| event(line));
    let as_of = Timestamp::from_millis(100 * 60_000);
    let report = correlator.unwrap().run(events, as_of).unwrap();
    let created = report.created().iter();
    (
        report.warnings().iter().map(ToString::to_string).collect(),
        created.map(|one| one.event().id().to_owned()).collect(),
    )
}

#[test]
fn several_rules_that_match_the_same_event_are_reported() {
    let rules = |list: &str| {
        format!(
            "
rules:
  - {list}:
      - {{ id: small, version: 3, events: [{{ as: o, kind: order, value: {{ amount: {{ lte: 100 }} }} }}], emit: {{ kind: small_order, entity: o }} }}
      - {{ id: large, events: [{{ as: o, kind: order, value: {{ amount: {{ gte: 100 }} }} }}], emit: {{ kind: large_order, entity: o }} }}
"
        )
    };
    let events = [
        "c 5 order s amount=100",
        "a 1 order s amount=99",
        "b 2 order s amount=101",
    ];
    let (warnings, created) = run(&rules("unique_match"), &events);
    let text = "rules `small`, `large`: several rules of `unique_match` match the same event";
    assert_eq!(warnings, [format!("{text} (event `c`)")]);
    assert_eq!(created, ["large#b", "large#c", "small#a", "small#c"]);
    let more = [&events[..], &["d 4 order s amount=100"]].concat();
    let (warnings, _) = run(&rules("unique_match"), &more);
    assert_eq!(warnings, [format!("{text} (2 events, first `d`)")]);
    assert_eq!(run(&rules("unique_match"), &events[1..]).0, [""; 0]);
    assert_eq!(run(&rules("first_match"), &events).0, [""; 0]);

    let rules = RuleSet::from_yaml(&rules("unique_match")).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let report = correlator.run(events.map(event), Timestamp::from_millis(6_000_000));
    let report = report.unwrap();
    let warning = &report.warnings()[0];
    assert_eq!((warning.rule(), warning.version()), ("small", 3));
    assert_eq!(warning.pattern(), None);
    let ids = vec!["small".to_owned(), "large".to_owned()];
    assert_eq!(warning.kind(), &WarningKind::MultipleMatches(ids));
}

/// A result that an exception excludes is a match. A disabled rule and an undecided match are
/// not.
#[test]
fn excluded_results_are_matches_of_unique_match() {
    let rules = |more: &str, exception: &str| {
        format!(
            "
exceptions: [{{ entities: [{exception}], reason: test, rules: [a] }}]
rules:
  - unique_match:
      - {{ id: a, events: [{{ as: x, kind: k }}], emit: {{ kind: p, entity: x }} }}
      - id: b
        {more}
        events: [{{ as: x, kind: k }}, {{ as: n, kind: n, count: 0 }}]
        time: [{{ from: x, to: n, max: 9m }}]
        emit: {{ kind: q, entity: x }}
"
        )
    };
    let events = ["1 0 k s"];
    let (warnings, created) = run(&rules("version: 2", "none"), &events);
    assert_eq!((warnings.len(), created.len()), (1, 2));
    let (warnings, created) = run(&rules("version: 2", "s"), &events);
    assert_eq!((warnings.len(), created), (1, vec!["b#1".to_owned()]));
    let (warnings, created) = run(&rules("enabled: false", "none"), &events);
    assert_eq!((warnings.len(), created.len()), (0, 1));
    let (warnings, created) = run(&rules("version: 2", "none"), &["1 95 k s"]);
    assert_eq!((warnings.len(), created.len()), (0, 1));
}

/// Compares the warnings with the results of separate rules. The events `m` are created by a
/// rule and are also base events.
#[test]
fn unique_match_agrees_with_separate_rules() {
    let items = [
        "{ id: d, events: [{ as: x, kinds: [k, m], value: { v: { lt: 5 } } }], emit: { kind: o, entity: x } }",
        "{ id: a, events: [{ as: x, kinds: [k, m], value: { v: { gt: 3 } } }], emit: { kind: o, entity: x } }",
        "{ id: c, events: [{ as: x, kinds: [k, m] }, { as: y, kind: l }], relate: [{ same: entity, of: [x, y] }], time: [{ from: x, to: y, max: 3m }], emit: { kind: o, entity: x } }",
    ];
    let maker = "\n  - { id: maker, events: [{ as: z, kind: l }], emit: { kind: m, entity: z, keep: [v] } }\n";
    let separate = format!("rules:\n  - {}{maker}", items.join("\n  - "));
    let unique = format!(
        "rules:\n  - unique_match:\n    - {}{maker}",
        items.join("\n    - ")
    );
    let mut seed: u64 = 37;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut combinations = std::collections::BTreeSet::new();
    for _ in 0..60 {
        let lines: Vec<String> = (0..8)
            .map(|i| {
                let kind = ["k", "k", "l"][random(3) as usize];
                format!("e{i} {} {kind} x{} v={}", random(12), random(3), random(8))
            })
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let correlate = |rules: &str| {
            let rules = RuleSet::from_yaml(rules).unwrap();
            let correlator = Correlator::new(rules, Topology::default()).unwrap();
            let events = lines.iter().map(|line| event(line));
            let as_of = Timestamp::from_millis(100 * 60_000);
            correlator.run(events, as_of).unwrap()
        };
        let (expected, found) = (correlate(&separate), correlate(&unique));
        assert_eq!(found.created(), expected.created());
        assert_eq!(found.incidents(), expected.incidents());
        assert_eq!(found.unexplained(), expected.unexplained());

        let mut counts = std::collections::BTreeMap::new();
        let created = expected.created().iter();
        let made = created.filter(|one| one.rule() == "maker");
        let given: Vec<Event> = lines.iter().map(|line| event(line)).collect();
        let bases = given.iter().chain(made.map(|one| one.event()));
        for base in bases {
            let has_result = |rule: &&str| {
                let mut created = expected.created().iter();
                created.any(|one| {
                    let of = one.events().get("x");
                    one.rule() == *rule && of.is_some_and(|of| of[0] == base.id())
                })
            };
            let rules: Vec<&str> = ["d", "a", "c"]
                .iter()
                .filter(|id| has_result(id))
                .copied()
                .collect();
            if rules.len() > 1 {
                let (events, first) = counts.entry(rules).or_insert((0, (base.at(), base.id())));
                *events += 1;
                *first = (base.at(), base.id()).min(*first);
            }
        }
        let mut expected: Vec<_> = counts
            .into_iter()
            .map(|(rules, (events, (_, first)))| {
                let rules: Vec<String> = rules.into_iter().map(str::to_owned).collect();
                combinations.insert(rules.clone());
                (rules, events, first.to_owned())
            })
            .collect();
        let warnings = found.warnings().iter();
        let mut found: Vec<_> = warnings
            .filter_map(|warning| match warning.kind() {
                WarningKind::MultipleMatches(rules) => {
                    assert_eq!(warning.rule(), rules[0]);
                    Some((
                        rules.clone(),
                        warning.events(),
                        warning.first_event().to_owned(),
                    ))
                }
                _ => None,
            })
            .collect();
        expected.sort();
        found.sort();
        assert_eq!(found, expected, "{lines:?}");
    }
    assert_eq!(combinations.len(), 4);
}

#[test]
fn a_comparison_of_values_without_numbers_is_reported() {
    let rule = "
    events: [{ as: a, kind: paid }, { as: b, kind: refund, count: { gte: 1 } }]
    relate: [{ value: back, of: b, gt: { value: price, of: a } }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: z, entity: a }
";
    let paid = "1 0 paid a price=3 back=\"3\"";
    assert_warnings(rule, &[paid, "2 1 refund a back=5", "3 1 refund a"], &[]);
    assert_warnings(
        rule,
        &["1 0 paid a price=\"3\"", "2 1 refund a price=5"],
        &[
            "rule `r`, entry `a`: the value `price` is a text instead of a number (event `1`)",
            "rule `r`, entry `b`: no event has the value `back` (event `2`)",
        ],
    );
}

#[test]
fn a_compared_sum_without_numbers_is_reported() {
    let rule = "
    events: [{ as: a, kind: paid }, { as: b, kind: refund, count: { gte: 1 } }]
    relate: [{ sum: back, of: b, gt: { value: price, of: a } }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: z, entity: a }
";
    let paid = "1 0 paid a price=3 back=\"3\"";
    assert_warnings(rule, &[paid, "2 1 refund a back=5", "3 1 refund a"], &[]);
    assert_warnings(
        rule,
        &[
            "1 0 paid a",
            "2 1 refund a back=5",
            "3 1 refund a back=\"5\"",
        ],
        &[
            "rule `r`, entry `a`: no event has the value `price` (event `1`)",
            "rule `r`, entry `b`: the value `back` is a text instead of a number (event `3`)",
        ],
    );
}

#[test]
fn a_weight_without_numbers_is_reported() {
    let rules = "
weights: [{ kind: hot, value: degrees }, { kinds: [stop, idle], value: minutes }]
rules:
  - id: r
    events: [{ as: a, kind: hot }, { as: b, kinds: [stop, idle], count: { gte: 1 } }]
    time: [{ from: a, to: b, max: 10m }]
    cause: a
";
    let found = |events: &[&str]| -> Vec<String> {
        let rules = RuleSet::from_yaml(rules).unwrap();
        let correlator = Correlator::new(rules, Topology::default()).unwrap();
        let events = events.iter().map(|line| event(line));
        let report = correlator
            .run(events, Timestamp::from_millis(3_600_000))
            .unwrap();
        report.warnings().iter().map(ToString::to_string).collect()
    };
    let hot = "1 0 hot a degrees=3";
    assert_eq!(found(&[hot, "2 1 stop a minutes=5", "3 2 idle a"]), [""; 0]);
    assert_eq!(
        found(&[hot, "2 1 stop a", "3 2 idle a"]),
        ["rule `r`, entry `b`: no event has the value `minutes` (2 events, first `2`)"]
    );
    assert_eq!(
        found(&["1 0 hot a degrees=\"3\"", "2 1 stop a minutes=5"]),
        ["rule `r`, entry `a`: the value `degrees` is a text instead of a number (event `1`)"]
    );
}

#[test]
fn a_preferred_value_without_numbers_is_reported() {
    let rule = "
    events: [{ as: a, kind: hot }, { as: b, kind: stop, count: { gte: 1 } }]
    time: [{ from: a, to: b, max: 10m }]
    cause: a
    prefer_largest: degrees
";
    let stop = "3 2 stop a";
    assert_warnings(rule, &["1 0 hot a degrees=3", "2 1 hot b", stop], &[]);
    assert_warnings(
        rule,
        &["1 0 hot a", "2 1 hot b", stop],
        &["rule `r`, entry `a`: no event has the value `degrees` (2 events, first `1`)"],
    );
    assert_warnings(
        rule,
        &["1 0 hot a degrees=\"3\"", "2 1 hot b degrees=3", stop],
        &["rule `r`, entry `a`: the value `degrees` is a text instead of a number (event `1`)"],
    );
}

#[test]
fn a_later_rule_does_not_provide_the_values_of_created_events() {
    let rules = "
rules:
  - { id: a, events: [{ as: x, kind: k }], emit: { kind: o, entity: x, keep: [v] } }
  - { id: b, events: [{ as: x, kind: l }], emit: { kind: p, entity: x, keep: [v] } }
  - { id: c, events: [{ as: x, kind: k }], emit: { kind: q, entity: x, keep: [v] } }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    for threads in [1, 3] {
        let correlator = correlator.clone().with_threads(threads);
        let events = ["1 0 k web", "2 1 l web v=3"].map(event);
        let report = correlator
            .run(events, Timestamp::from_millis(60_000))
            .unwrap();
        let warnings = report.warnings().iter();
        let found: Vec<(&str, usize)> = warnings.map(|one| (one.rule(), one.events())).collect();
        assert_eq!(found, [("a", 1), ("c", 1)]);
    }
}
