#![cfg(feature = "yaml")]

use chainette::{
    ConditionState, ConditionType, Correlator, Event, ExplainError, Explanation, RuleSet,
    Timestamp, Topology,
};

const RULES: &str = "
ignore: [{ same: user, values: [guest] }]
rules:
  - id: unpaid
    events: [{ as: o, kind: order }, { as: p, kind: paid, count: 0 }]
    relate: [{ same: user, of: [o, p] }]
    time: [{ from: o, to: p, max: 10m }]
    emit: { kind: unpaid, entity: o }
  - id: burst
    events: [{ as: o, kind: order, count: { gte: 4, distinct: entity }, span: 5m }]
    relate: [{ same: user, of: [o] }]
    emit: { kind: burst, entity: o }
  - id: refunds
    events: [{ as: r, kind: refund, count: { gte: 2 }, sum: { load: { gte: 10 } }, span: 5m }]
    emit: { kind: refunds, entity: r }
  - id: totals
    events: [{ as: r, kind: total, sum: { cost: { gte: 5 }, load: { gte: 10 } }, span: 5m }]
    emit: { kind: totals, entity: r }
  - id: cuts-off
    events:
      - { as: c, kind: down, silent: allowed }
      - { as: e, kind: lost, tags: [x, y], count: { gte: 1 } }
    relate: [{ cut_off: on, from: c, to: e }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
  - id: loaded
    events: [{ as: h, kind: hot, value: { load: { gte: 1, lt: 5 } } }]
    emit: { kind: loaded, entity: h }
  - id: stands-out
    events: [{ as: t, kind: warm, value: { load: { gte: 5, peers: { group: line, ratio: { gte: 2 }, count: { gte: 2 }, within: 2m } } } }]
    emit: { kind: stands_out, entity: t }
  - id: chain
    events: [{ as: f, kind: step }, { as: g, kind: step }, { as: h, kind: end }]
    time: [{ from: f, to: g, max: 5m }, { from: g, to: h, max: 5m }]
    emit: { kind: chain, entity: h }
  - id: uses
    events: [{ as: a, kind: slow }, { as: b, kind: busy }]
    relate: [{ linked: uses, from: a, to: b, hops: 2 }]
    time: [{ from: b, to: a, max: 5m }]
    cause: b
  - id: spreads
    events: [{ as: c, kind: leak, silent: allowed }, { as: e, kind: wet }]
    relate: [{ linked: uses, from: c, to: e }, { different: entity, of: [c, e] }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
  - id: moved
    events: [{ as: a, kind: login }, { as: b, kind: visit, count: { gte: 1 } }]
    relate: [{ different: user, of: [a, b] }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: moved, entity: a }
";

const TOPOLOGY: &str = "
undirected: [on]
origins: [o]
links: [[o, on, a], [a, on, b], [o, on, c], [w, uses, x], [x, uses, y], [y, uses, z]]
groups: { line: { one: [a, b, c] } }
";

/// `id minute kind entity [user=text | load=number | tag=text | source=text]`.
fn event(line: &str) -> Event {
    let mut words = line.split(' ');
    let mut next = || words.next().unwrap();
    let (id, minute, kind, entity) = (next(), next(), next(), next());
    let at = Timestamp::from_millis(minute.parse::<i64>().unwrap() * 60_000);
    words.fold(Event::new(id, kind, entity, at), |event, word| {
        let (name, text) = word.split_once('=').unwrap();
        match name {
            "tag" => event.with_tag(text),
            "source" => event.with_source(text),
            "load" | "cost" => {
                event.with_value(name, chainette::Number::new(text.parse().unwrap()).unwrap())
            }
            _ => event.with_value(name, text),
        }
    })
}

fn explain(events: &[&str], ask: impl Fn(&chainette::Explainer<'_>) -> Explanation) -> Explanation {
    let rules = RuleSet::from_yaml(RULES).unwrap();
    let topology = Topology::from_yaml(TOPOLOGY).unwrap();
    let correlator = Correlator::new(rules, topology).unwrap();
    let events = events.iter().map(|line| event(line));
    let as_of = Timestamp::from_millis(30 * 60_000);
    ask(&correlator.explainer(events, as_of).unwrap())
}

/// The events, the rule, the given ids, the failed condition and the reason.
type Case<'a> = (&'a [&'a str], &'a str, &'a [&'a str], &'a str, &'a str);

/// The events, the entity, the given ids, and the failed condition with the reason.
type SilentCase<'a> = (
    &'a [&'a str],
    &'a str,
    &'a [&'a str],
    Option<(&'a str, &'a str)>,
);

#[test]
fn the_failed_condition_contains_the_reason() {
    let cases: [Case<'_>; 27] = [
        (
            &[
                "a1 0 login s user=u",
                "b1 1 visit s user=v",
                "b2 1 visit s user=u",
            ],
            "moved",
            &["a1", "b1", "b2"],
            "`a`, `b` have different values (value `user`)",
            "a1: `u`, b1: `v`, b2: `u`",
        ),
        (
            &["a1 0 login s user=u", "b1 1 visit s"],
            "moved",
            &["a1", "b1"],
            "`a`, `b` have different values (value `user`)",
            "a1: `u`, b1: none",
        ),
        (
            &["a1 0 login s user=u", "b1 1 visit s user=u"],
            "moved",
            &["b1"],
            "`a`, `b` have different values (value `user`)",
            "no other events satisfy this and the previous conditions",
        ),
        (
            &["o1 0 order s user=u", "p1 4 paid t user=u"],
            "unpaid",
            &["o1"],
            "no event matches `p` with its relations and time limits",
            "p1",
        ),
        (
            &["o1 25 order s user=u"],
            "unpaid",
            &["o1"],
            "no event matches `p` with its relations and time limits",
            "the absence is confirmed at 1970-01-01T00:35:00Z, after the end of the events at \
             1970-01-01T00:30:00Z",
        ),
        (
            &["o1 0 order s"],
            "unpaid",
            &["o1"],
            "`o`, `p` have the same value `user`",
            "o1: none",
        ),
        (
            &["o1 0 order s user=guest"],
            "unpaid",
            &["o1"],
            "`o`, `p` have the same value `user`",
            "o1: `guest` (excluded by `ignore`)",
        ),
        (
            &["o1 0 order s user=u", "o2 0 order s user=v"],
            "burst",
            &["o1", "o2"],
            "the events of `o` have the same value `user`",
            "o1: `u`, o2: `v`",
        ),
        (
            &[
                "o1 0 order s user=u",
                "o2 1 order t user=u",
                "o3 2 order t user=u",
                "o4 3 order v user=u",
                "o5 9 order w user=u",
            ],
            "burst",
            &["o1"],
            "`o` has at least 4 distinct values (entity) within 5m",
            "at most 3",
        ),
        (
            &["c1 0 down a", "e1 1 lost b tag=y", "e2 9 lost b tag=y"],
            "cuts-off",
            &["c1", "e1", "e2"],
            "`e` occurs between 0s and 5m after `c`",
            "1m to 9m",
        ),
        (
            &["s1 3 step a", "s2 0 step a", "z1 9 end a"],
            "chain",
            &["s1", "s2", "z1"],
            "`h` occurs between 0s and 5m after `g`",
            "6m",
        ),
        (
            &["c1 0 down a", "e1 6 lost b tag=y"],
            "cuts-off",
            &["c1", "e1"],
            "`e` occurs between 0s and 5m after `c`",
            "6m",
        ),
        (
            &["c1 0 down a", "e1 6 lost b tag=y"],
            "cuts-off",
            &["e1"],
            "`e` occurs between 0s and 5m after `c`",
            "no other events satisfy this and the previous conditions",
        ),
        (
            &["h1 0 hot a load=5", "h2 0 hot a"],
            "loaded",
            &[],
            "`h` selects events with kind `hot`, `load` >= 1, `load` < 5",
            "no event",
        ),
        (
            &["c1 0 down a", "e1 6 lost b"],
            "cuts-off",
            &["c1", "e1"],
            "the entries of the rule select all given events",
            "no entry selects e1 (kind `lost`)",
        ),
        (
            &["a1 1 slow w", "a2 1 slow w", "b1 0 busy y"],
            "uses",
            &["a1", "a2"],
            "the entries of the rule select all given events",
            "several events are given for an entry with a single event",
        ),
        (
            &["a1 1 slow w", "b1 0 busy z"],
            "uses",
            &["a1", "b1"],
            "a path of at most 2 links `uses` leads from `a` to `b`",
            "`w` has no path to `z`",
        ),
        (
            &["a1 1 slow w source=1", "b1 0 busy y source=1"],
            "uses",
            &["a1", "b1"],
            "each entry matches a different event with a different source",
            "the events have the same source",
        ),
        (
            &[
                "r1 0 refund a load=4.1",
                "r2 3 refund a load=0.2",
                "r3 6 refund a load=5",
                "r4 9 refund a load=9",
            ],
            "refunds",
            &["r1"],
            "the sum of `load` of `r` is at least 10 within 5m",
            "at most 4.3",
        ),
        (
            &[
                "r1 0 refund a",
                "r2 3 refund a load=4",
                "r3 3 refund a load=9",
            ],
            "refunds",
            &["r1"],
            "the sum of `load` of `r` is at least 10 within 5m",
            "no event has a number `load`",
        ),
        (
            &["r1 0 total a load=4 cost=6"],
            "totals",
            &["r1"],
            "the sum of `load` of `r` is at least 10 within 5m",
            "at most 4",
        ),
        (
            &[
                "t1 0 warm a load=9",
                "t2 0 warm b load=4",
                "t3 0 warm c load=6",
            ],
            "stands-out",
            &["t1"],
            "the entries of the rule select all given events",
            "no entry selects t1 (`load` is 9, and the median of 2 other members is 5)",
        ),
        (
            &[
                "t1 0 warm a load=9",
                "t2 3 warm b load=4",
                "t3 0 warm c load=1",
            ],
            "stands-out",
            &["t1"],
            "the entries of the rule select all given events",
            "no entry selects t1 (the number of other members with `load` is 1)",
        ),
        (
            &["t1 29 warm a load=9"],
            "stands-out",
            &["t1"],
            "the entries of the rule select all given events",
            "no entry selects t1 (the comparison of `load` ends at 1970-01-01T00:31:00Z, after \
             the end of the events at 1970-01-01T00:30:00Z)",
        ),
        (
            &[
                "t1 0 warm a load=4",
                "t2 0 warm b load=1",
                "t3 0 warm c load=1",
            ],
            "stands-out",
            &["t1"],
            "the entries of the rule select all given events",
            "no entry selects t1 (kind `warm`)",
        ),
        (
            &[],
            "stands-out",
            &[],
            "`t` selects events with kind `warm`, `load` >= 5, `load` >= 2 times the median of \
             at least 2 other members of its group `line` within 2m",
            "no event",
        ),
        (
            &[],
            "uses",
            &[],
            "`a` selects events with kind `slow`",
            "no event",
        ),
    ];
    for (events, rule, ids, requirement, found) in cases {
        let explanation = explain(events, |of| of.explain(rule, ids).unwrap());
        let failed = explanation.failed().unwrap();
        assert_eq!(
            (failed.requirement(), failed.found()),
            (requirement, Some(found))
        );
        assert!(!explanation.is_match() && explanation.events().is_empty());
        let selects = !requirement.starts_with("the entries of the rule");
        assert_eq!(explanation.selects_events(), selects);
        let conditions = explanation.conditions().iter().map(|one| one.state());
        let after = conditions.skip_while(|state| *state != ConditionState::Failed);
        assert!(
            after
                .skip(1)
                .all(|state| state == ConditionState::NotEvaluated)
        );
    }
}

#[test]
fn a_cause_without_an_event_is_explained() {
    let real = ["c1 0 down a", "e1 2 lost b tag=x", "e2 20 lost b tag=x"];
    let cases: [SilentCase<'_>; 6] = [
        (&real, "b", &["e1"], None),
        (&real, "a", &["e2"], None),
        (
            &real,
            "a",
            &["e1"],
            Some((
                "one cause without an event explains all given events",
                "c1 explains the events",
            )),
        ),
        (
            &real,
            "o",
            &["e1"],
            Some((
                "`c` is the entity `o` without an event",
                "an origin cannot be a cause without an event",
            )),
        ),
        (
            &real,
            "c",
            &["e1"],
            Some((
                "a failure of `c` cuts off `e` over links `on`",
                "`c` does not cut off `b`",
            )),
        ),
        (
            &real,
            "b",
            &["e1", "e2"],
            Some((
                "`e` occurs between 0s and 5m after `c`",
                "no time of the cause satisfies the time limits for all events",
            )),
        ),
    ];
    for (events, entity, ids, expected) in cases {
        let explanation = explain(events, |of| {
            of.explain_silent("cuts-off", entity, ids).unwrap()
        });
        let failed = explanation.failed();
        let failed = failed.map(|failed| (failed.requirement(), failed.found().unwrap()));
        assert_eq!(failed, expected);
    }
}

#[test]
fn a_match_lists_its_events() {
    let refunds = ["r1 0 refund a load=9.1", "r2 3 refund a load=0.9"];
    let explanation = explain(&refunds, |of| of.explain("refunds", &["r2"]).unwrap());
    let found: Vec<_> = explanation
        .conditions()
        .iter()
        .map(|one| one.found())
        .collect();
    assert_eq!(found, [Some("r1, r2"), Some("2 events"), Some("10")]);

    let events = ["a1 1 slow w", "b1 0 busy y", "b2 0 busy x"];
    let explanation = explain(&events, |of| of.explain("uses", &["b1"]).unwrap());
    assert!(explanation.is_match());
    assert_eq!((explanation.rule(), explanation.version()), ("uses", 1));
    assert_eq!(explanation.events()["a"], ["a1"]);
    assert_eq!(explanation.events()["b"], ["b1"]);
    let found: Vec<_> = explanation
        .conditions()
        .iter()
        .map(|one| one.found())
        .collect();
    assert_eq!(
        found,
        [Some("a1"), Some("b1"), Some("1m"), Some("`w` to `y`")]
    );

    // The time limit requires `s2` for `f` and `s1` for `g`.
    let steps = ["s1 3 step a", "s2 0 step a", "z1 4 end a"];
    let chain = explain(&steps, |of| of.explain("chain", &["s1", "s2"]).unwrap());
    assert_eq!(
        (&chain.events()["f"][0], &chain.events()["g"][0]),
        (&"s2".into(), &"s1".into())
    );

    explain(&events, |of| {
        let error = |found: Result<Explanation, ExplainError>| found.unwrap_err();
        assert_eq!(
            error(of.explain("x", &[])),
            ExplainError::UnknownRule("x".into())
        );
        assert_eq!(
            error(of.explain("uses", &["x"])),
            ExplainError::UnknownEvent("x".into())
        );
        let not_silent = ExplainError::NotSilent("uses".into());
        assert_eq!(error(of.explain_silent("uses", "x", &[])), not_silent);
        explanation.clone()
    });
}

#[test]
fn an_explanation_lists_different_values() {
    let events = [
        "a1 0 login s user=u",
        "b1 1 visit s user=v",
        "b2 1 visit s user=guest",
    ];
    let explanation = explain(&events, |of| of.explain("moved", &["a1"]).unwrap());
    assert!(explanation.is_match());
    let found: Vec<_> = explanation
        .conditions()
        .iter()
        .map(|of| of.found())
        .collect();
    assert_eq!(
        *found.last().unwrap(),
        Some("a1: `u`, b1: `v`, b2: `guest`")
    );

    let explanation = explain(&["e1 1 wet x"], |of| {
        of.explain_silent("spreads", "w", &["e1"]).unwrap()
    });
    assert!(explanation.is_match());
    let mut conditions = explanation.conditions().iter();
    let different = conditions.find(|of| of.requirement().contains("different values"));
    assert_eq!(different.unwrap().found(), Some("e1: `x`"));
}

#[test]
fn an_explanation_lists_the_events_that_a_function_rejects() {
    let functions = chainette::Functions::new().with("in_order", |events| {
        events.windows(2).all(|pair| pair[0].id() < pair[1].id())
    });
    let rules = "
rules:
  - id: r
    events:
      - { as: a, kind: a }
      - { as: b, kind: b, count: { gte: 1 } }
      - { as: c, kind: c, count: 0 }
    relate: [{ function: in_order, of: [a, b] }, { function: in_order, of: [a, c] }]
    time: [{ from: a, to: b, max: 5m }, { from: a, to: c, max: 5m }]
    emit: { kind: d, entity: a }
";
    let rules = RuleSet::from_yaml_with(rules, functions).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = [
        "3 0 a x", "1 1 b x", "2 1 b x", "4 1 b x", "5 2 c x", "6 90 a x", "7 91 b x",
    ];
    let as_of = Timestamp::from_millis(200 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    let explain = |events: &[&str]| -> Vec<(String, Option<String>)> {
        let explanation = explainer.explain("r", events).unwrap();
        let conditions = explanation.conditions().iter();
        conditions
            .filter(|condition| condition.state() != ConditionState::NotEvaluated)
            .map(|condition| {
                let found = condition.found().map(str::to_owned);
                (condition.requirement().to_owned(), found)
            })
            .collect()
    };
    let requirement = "function `in_order` returns `true` for `a`, `b`".to_owned();
    let rejected = |events: &str| Some(format!("`false` for {events}"));
    let failed = explain(&["3", "1", "2", "4"]).pop().unwrap();
    assert_eq!(failed, (requirement.clone(), rejected("(3, 1), (3, 2)")));
    let absent = "no event matches `c` with its relations and time limits".to_owned();
    let failed = explain(&["3", "4"]).pop().unwrap();
    assert_eq!(failed, (absent, Some("5".to_owned())));
    let conditions = explain(&["6", "7"]);
    assert!(conditions.contains(&(requirement, None)));
    let functions = conditions
        .iter()
        .filter(|(text, _)| text.starts_with("function"));
    assert_eq!(functions.count(), 1, "the absence includes its function");
    assert!(explainer.explain("r", &["6", "7"]).unwrap().is_match());
}

#[test]
fn an_explanation_finds_related_events_among_other_events() {
    let rules = "
rules:
  - id: pair
    events: [{ as: a, kind: a }, { as: b, kind: b }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 9m }]
    emit: { kind: pair, entity: a }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let events = ["a1 0 a x", "a2 1 a y", "b1 2 b x", "b2 3 b y"].map(event);
    let as_of = Timestamp::from_millis(3_600_000);
    let explainer = correlator.explainer(events, as_of).unwrap();
    assert!(explainer.explain("pair", &["a1", "b1"]).unwrap().is_match());
    assert!(explainer.explain("pair", &["a2", "b2"]).unwrap().is_match());
    assert!(!explainer.explain("pair", &["a1", "b2"]).unwrap().is_match());
}

#[test]
fn an_explanation_names_the_previous_rule_with_a_result() {
    let rules = "
rules:
  - first_match:
      - id: failed
        events: [{ as: j, kind: job }, { as: e, kind: error }]
        relate: [{ same: entity, of: [j, e] }]
        time: [{ from: j, to: e, max: 10m }]
        emit: { kind: failed_job, entity: j }
      - id: other
        events: [{ as: j, kind: job }]
        emit: { kind: completed_job, entity: j }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let events = ["a 0 job x", "e 4 error x", "b 1 job y"].map(event);
    let explain = |minutes: i64, job: &str| {
        let as_of = Timestamp::from_millis(minutes * 60_000);
        let explainer = correlator.explainer(events.clone(), as_of).unwrap();
        let explanation = explainer.explain("other", &[job]).unwrap();
        let failed = explanation.failed()?;
        assert_eq!(
            failed.requirement(),
            "no previous rule of `first_match` has a result for the event of `j`"
        );
        Some(failed.found().unwrap().to_owned())
    };
    assert_eq!(
        explain(10, "a").unwrap(),
        "rule `failed` has the result failed#a+e"
    );
    assert_eq!(
        explain(10, "b").unwrap(),
        "the previous rules are decided at 1970-01-01T00:11:00Z, after the end of the events at \
         1970-01-01T00:10:00Z"
    );
    assert_eq!(explain(11, "b"), None);
}

#[test]
fn an_explanation_lists_the_groups_that_are_not_shared() {
    let topology = "groups: { line: { l1: [x], l2: [x, y], l3: [z] } }";
    let rules = "
rules:
  - id: neighbors
    events: [{ as: a, kind: jam }, { as: b, kind: slow }]
    relate: [{ shared: { group: line }, of: [a, b] }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: neighbors, entity: a }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let events = ["j 0 jam x", "s 1 slow y", "t 2 slow z", "u 3 slow w"].map(event);
    let as_of = Timestamp::from_millis(600_000);
    let explainer = correlator.explainer(events, as_of).unwrap();
    let explain = |other: &str| explainer.explain("neighbors", &["j", other]).unwrap();
    assert!(explain("s").is_match());
    for (other, found) in [
        ("t", "j: `l1`, `l2`, t: `l3`"),
        ("u", "j: `l1`, `l2`, u: none"),
    ] {
        let explanation = explain(other);
        let failed = explanation.failed().unwrap();
        assert_eq!(
            failed.requirement(),
            "`a`, `b` have at least one value in common (group `line`)"
        );
        assert_eq!(failed.found(), Some(found));
    }
}

#[test]
fn a_shared_group_of_an_absent_event_is_part_of_the_absence() {
    let topology = "groups: { line: { l1: [x, y], l2: [z] } }";
    let rules = "
rules:
  - id: alone
    events: [{ as: a, kind: jam }, { as: b, kind: slow, count: 0 }]
    relate: [{ shared: { group: line }, of: [a, b] }]
    time: [{ from: a, to: b, max: 5m }]
    emit: { kind: alone, entity: a }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let events = ["j 0 jam x", "k 0 jam z", "s 1 slow y"].map(event);
    let as_of = Timestamp::from_millis(600_000);
    let explainer = correlator.explainer(events, as_of).unwrap();
    let explanation = explainer.explain("alone", &["j"]).unwrap();
    let requirements: Vec<&str> = explanation
        .conditions()
        .iter()
        .map(|condition| condition.requirement())
        .collect();
    assert_eq!(
        requirements,
        [
            "`a` selects events with kind `jam`",
            "no event matches `b` with its relations and time limits"
        ]
    );
    assert_eq!(explanation.failed().unwrap().found(), Some("s"));
    assert!(explainer.explain("alone", &["k"]).unwrap().is_match());
}

#[test]
fn an_explanation_names_the_exception() {
    let topology = "{ origins: [noc], links: [[noc, feeds, x], [noc, feeds, y]] }";
    let rules = "
exceptions:
  - { rules: [short, down], entities: [x], reason: test machine }
rules:
  - first_match:
      - id: short
        events: [{ as: j, kind: job, value: { load: { lt: 5 } } }]
        emit: { kind: short_job, entity: j }
      - { id: other, events: [{ as: j, kind: job }], emit: { kind: long_job, entity: j } }
  - id: down
    events:
      - { as: d, kind: device_down, silent: allowed }
      - { as: u, kind: unreachable }
    relate: [{ cut_off: feeds, from: d, to: u }]
    time: [{ from: d, to: u, max: 5m }]
    cause: d
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let events = [
        "a 0 job x load=1",
        "b 0 job y load=1",
        "u 0 unreachable x",
        "v 0 unreachable y",
        "d 9 device_down x",
        "w 9 unreachable x",
    ];
    let as_of = Timestamp::from_millis(3_600_000);
    let explainer = correlator.explainer(events.map(event), as_of).unwrap();
    let failed = |explanation: Explanation| {
        let failed = explanation.failed()?;
        Some((
            failed.requirement().to_owned(),
            failed.found().unwrap().to_owned(),
        ))
    };
    let excluded = |name: &str| {
        Some((
            format!("no exception applies to `{name}`"),
            "the exception `test machine` applies".to_owned(),
        ))
    };
    let explain = |rule: &str, event: &str| failed(explainer.explain(rule, &[event]).unwrap());
    assert_eq!(explain("short", "a"), excluded("j"));
    assert_eq!(explain("short", "b"), None);
    assert_eq!(
        explain("other", "a"),
        Some((
            "no previous rule of `first_match` has a result for the event of `j`".to_owned(),
            "rule `short` has a result that an exception excludes".to_owned()
        ))
    );
    assert_eq!(explain("down", "w"), excluded("d"));
    let silent = |entity: &str, event: &str| {
        failed(explainer.explain_silent("down", entity, &[event]).unwrap())
    };
    assert_eq!(silent("x", "u"), excluded("d"));
    assert_eq!(silent("y", "v"), None);
}

/// The events, the rule, the given ids, the type of a condition, its state, and the required
/// and the found values.
#[cfg(feature = "serde")]
type ValueCase<'a> = (
    &'a [&'a str],
    &'a str,
    &'a [&'a str],
    &'a str,
    &'a str,
    serde_json::Value,
    serde_json::Value,
);

#[cfg(feature = "serde")]
#[test]
fn a_condition_contains_the_required_and_the_found_values() {
    use serde_json::json;
    let refund = ["r1 0 refund a load=9.1", "r2 3 refund a load=0.9"];
    let burst = [
        "o1 0 order s user=u",
        "o2 1 order t user=u",
        "o3 2 order t user=u",
        "o4 3 order v user=u",
    ];
    let warm = [
        "t1 0 warm a load=9",
        "t2 0 warm b load=4",
        "t3 0 warm c load=6",
    ];
    let moved = [
        "a1 0 login s user=u",
        "b1 1 visit s user=v",
        "b2 1 visit s user=u",
    ];
    let user = json!({ "field": { "value": "user" } });
    let limits = json!({ "gte": 5.0, "peers": {
        "group": "line", "ratio": { "gte": 2.0 }, "count": { "gte": 2 }, "within_ms": 120_000,
    } });
    let cut = ["c1 0 down a", "e1 1 lost b tag=y"];
    let satisfied = "satisfied";
    let failed = "failed";
    let cases: Vec<ValueCase<'_>> = vec![
        (
            &cut,
            "cuts-off",
            &["e1"],
            "events",
            satisfied,
            json!({ "kinds": ["down"] }),
            json!({ "events": ["c1"] }),
        ),
        (
            &["h1 0 hot a load=5"],
            "loaded",
            &[],
            "events",
            failed,
            json!({ "kinds": ["hot"], "values": { "load": { "gte": 1.0, "lt": 5.0 } } }),
            json!({}),
        ),
        (
            &warm,
            "stands-out",
            &[],
            "events",
            failed,
            json!({ "kinds": ["warm"], "values": { "load": limits } }),
            json!({}),
        ),
        (
            &warm,
            "stands-out",
            &["t1"],
            "given",
            failed,
            json!({}),
            json!({ "not_selected": { "t1": { "value": "load", "found": 9.0, "median": 5.0, "members": 2 } } }),
        ),
        (
            &["t1 0 warm a load=9"],
            "stands-out",
            &["t1"],
            "given",
            failed,
            json!({}),
            json!({ "not_selected": { "t1": { "value": "load", "members": 0 } } }),
        ),
        (
            &["t1 29 warm a load=9"],
            "stands-out",
            &["t1"],
            "given",
            failed,
            json!({}),
            json!({ "not_selected": { "t1": { "value": "load", "until": "1970-01-01T00:31:00Z" } } }),
        ),
        (
            &["c1 0 down a", "e1 1 lost b"],
            "cuts-off",
            &["e1"],
            "given",
            failed,
            json!({}),
            json!({ "not_selected": { "e1": { "kind": "lost" } } }),
        ),
        (
            &["a1 1 slow w", "a2 1 slow w"],
            "uses",
            &["a1", "a2"],
            "given",
            failed,
            json!({}),
            json!({}),
        ),
        (
            &["a1 1 slow w source=1", "b1 0 busy y source=1"],
            "uses",
            &["a1", "b1"],
            "source",
            failed,
            json!({}),
            json!({}),
        ),
        (
            &["c1 0 down a", "e1 1 lost b tag=y", "e2 3 lost b tag=y"],
            "cuts-off",
            &["c1", "e1", "e2"],
            "time",
            satisfied,
            json!({ "min_ms": 0, "max_ms": 300_000 }),
            json!({ "min_ms": 60_000, "max_ms": 180_000 }),
        ),
        (
            &["c1 0 down a", "e1 6 lost b tag=y"],
            "cuts-off",
            &["c1", "e1"],
            "time",
            failed,
            json!({ "min_ms": 0, "max_ms": 300_000 }),
            json!({ "min_ms": 360_000, "max_ms": 360_000 }),
        ),
        (
            &["c1 0 down a", "e1 6 lost b tag=y"],
            "cuts-off",
            &["e1"],
            "time",
            failed,
            json!({ "min_ms": 0, "max_ms": 300_000 }),
            json!({}),
        ),
        (
            &burst,
            "burst",
            &["o1"],
            "same",
            satisfied,
            user.clone(),
            json!({ "common": ["u"] }),
        ),
        (
            &["o1 0 order s user=u", "o2 0 order s"],
            "burst",
            &["o1", "o2"],
            "same",
            failed,
            user.clone(),
            json!({ "values": { "o1": ["u"], "o2": [] } }),
        ),
        (
            &["o1 0 order s user=guest"],
            "unpaid",
            &["o1"],
            "same",
            failed,
            user.clone(),
            json!({ "values": { "o1": [] }, "ignored": { "o1": ["guest"] } }),
        ),
        (
            &moved,
            "moved",
            &["a1", "b1"],
            "different",
            satisfied,
            user.clone(),
            json!({ "values": { "a1": ["u"], "b1": ["v"] } }),
        ),
        (
            &moved,
            "moved",
            &["a1", "b2"],
            "different",
            failed,
            user,
            json!({ "values": { "a1": ["u"], "b2": ["u"] } }),
        ),
        (
            &["a1 1 slow w", "b1 0 busy y"],
            "uses",
            &["a1"],
            "linked",
            satisfied,
            json!({ "link": "uses", "hops": 2 }),
            json!({ "from": ["w"], "to": ["y"] }),
        ),
        (
            &["a1 1 slow w", "b1 0 busy z"],
            "uses",
            &["a1", "b1"],
            "linked",
            failed,
            json!({ "link": "uses", "hops": 2 }),
            json!({ "missing": { "w": ["z"] } }),
        ),
        (
            &cut,
            "cuts-off",
            &["c1", "e1"],
            "cut_off",
            satisfied,
            json!({ "link": "on" }),
            json!({ "from": ["a"], "to": ["b"] }),
        ),
        (
            &["c1 0 down c", "e1 1 lost b tag=y"],
            "cuts-off",
            &["c1", "e1"],
            "cut_off",
            failed,
            json!({ "link": "on" }),
            json!({ "missing": { "c": ["b"] } }),
        ),
        (
            &refund,
            "refunds",
            &["r2"],
            "count",
            satisfied,
            json!({ "gte": 2, "within_ms": 300_000 }),
            json!({ "count": 2 }),
        ),
        (
            &burst,
            "burst",
            &["o1"],
            "count",
            failed,
            json!({ "gte": 4, "distinct": "entity", "within_ms": 300_000 }),
            json!({ "count": 3 }),
        ),
        (
            &refund,
            "refunds",
            &["r2"],
            "sum",
            satisfied,
            json!({ "value": "load", "gte": 10.0, "within_ms": 300_000 }),
            json!({ "sum": 10.0 }),
        ),
        (
            &["r1 0 refund a load=4.1", "r2 3 refund a load=0.2"],
            "refunds",
            &["r1"],
            "sum",
            failed,
            json!({ "value": "load", "gte": 10.0, "within_ms": 300_000 }),
            json!({ "sum": 4.3 }),
        ),
        (
            &["r1 0 refund a", "r2 3 refund a load=4"],
            "refunds",
            &["r1"],
            "sum",
            failed,
            json!({ "value": "load", "gte": 10.0, "within_ms": 300_000 }),
            json!({}),
        ),
        (
            &["o1 0 order s user=u"],
            "unpaid",
            &["o1"],
            "absent",
            satisfied,
            json!({ "kinds": ["paid"] }),
            json!({}),
        ),
        (
            &["o1 0 order s user=u", "p1 4 paid t user=u"],
            "unpaid",
            &["o1"],
            "absent",
            failed,
            json!({ "kinds": ["paid"] }),
            json!({ "events": ["p1"] }),
        ),
        (
            &["o1 25 order s user=u"],
            "unpaid",
            &["o1"],
            "absent",
            failed,
            json!({ "kinds": ["paid"] }),
            json!({ "until": "1970-01-01T00:35:00Z" }),
        ),
    ];
    for (events, rule, ids, name, state, expected, found) in cases {
        let explanation = explain(events, |of| of.explain(rule, ids).unwrap());
        let condition = explanation.conditions().iter().find(|condition| {
            condition.condition_type().to_string() == name
                && (condition.state() == ConditionState::Failed) == (state == "failed")
        });
        let condition = condition.unwrap_or_else(|| panic!("{rule} {ids:?}: no `{name}`"));
        let condition = serde_json::to_value(condition).unwrap();
        assert_eq!(condition["state"], state, "{rule} {ids:?}");
        assert_eq!(condition["expected"], expected, "{rule} {ids:?}");
        assert_eq!(condition["found"], found, "{rule} {ids:?}: {name}");
    }
}

#[cfg(feature = "serde")]
#[test]
fn the_conditions_of_a_cause_without_an_event_contain_values() {
    use serde_json::json;
    let events = ["c1 0 down a", "e1 2 lost b tag=x", "e2 20 lost b tag=x"];
    let ask = |entity: &str, id: &str| {
        let explanation = explain(&events, |of| {
            of.explain_silent("cuts-off", entity, &[id]).unwrap()
        });
        serde_json::to_value(&explanation).unwrap()
    };
    let found = ask("a", "e1");
    let conditions = found["conditions"].as_array().unwrap();
    assert_eq!(
        conditions[0],
        json!({
            "type": "silent", "entries": ["c"], "state": "satisfied",
            "expected": { "entity": "a" }, "found": {},
            "text": "`c` is the entity `a` without an event",
        })
    );
    assert_eq!(
        *conditions.last().unwrap(),
        json!({
            "type": "unexplained", "entries": ["c"], "state": "failed",
            "expected": { "entity": "a" }, "found": { "events": ["c1"] },
            "text": "one cause without an event explains all given events: c1 explains the events",
        })
    );
    assert_eq!(
        (&found["matches"], &found["from"]),
        (&json!(false), &json!({}))
    );
    let found = ask("b", "e1");
    assert_eq!(found["matches"], true);
    assert_eq!(found["from"], json!({ "c": [], "e": ["e1"] }));
    let found = ask("o", "e1");
    assert_eq!(found["conditions"][0]["state"], "failed");
    assert_eq!(found["conditions"][1]["state"], "not_evaluated");
    assert_eq!(found["conditions"][1]["found"], json!({}));
}

const RESULTS: &str = "
exceptions: [{ entities: [d], reason: test machine }]
rules:
  - first_match:
      - id: failed
        provisional: true
        events:
          - { as: j, kind: job }
          - { as: e, kind: error, count: { gte: 2 }, sum: { load: { gte: 5 } } }
        relate: [{ same: entity, of: [j, e] }]
        time: [{ from: j, to: e, max: 10m }]
        emit: { kind: failed_job, entity: j }
      - id: silent
        provisional: true
        events:
          - { as: j, kind: job }
          - { as: e, kind: error, count: 0 }
        relate: [{ shared: { group: line }, of: [j, e] }]
        time: [{ from: j, to: e, max: 6m }]
        emit: { kind: silent_job, entity: j }
      - id: other
        events: [{ as: j, kind: job }]
        emit: { kind: other_job, entity: j }
  - id: again
    events: [{ as: r, kinds: [failed_job, silent_job], count: { gte: 2, distinct: entity }, span: 9m }]
    emit: { kind: repeated, entity: r }
  - id: far
    events: [{ as: a, kind: job }, { as: b, kind: error, count: { gte: 1 } }]
    relate: [{ different: entity, of: [a, b] }, { linked: on, from: a, to: b, hops: 2 }]
    time: [{ from: a, to: b, min: -2m, max: 3m }]
    emit: { kind: far_error, entity: a }
";

/// Requires that the found values of satisfied conditions satisfy the required values.
fn check_values(explanation: &Explanation) -> usize {
    use chainette::{ConditionType, ConditionValue};
    let mut checked = 0;
    let conditions = explanation.conditions().iter();
    for condition in conditions.filter(|one| one.state() == ConditionState::Satisfied) {
        let number = |values: &std::collections::BTreeMap<String, ConditionValue>, name: &str| {
            Some(match values.get(name)? {
                ConditionValue::Integer(integer) => *integer as f64,
                ConditionValue::Number(number) => number.get(),
                other => panic!("{other:?}"),
            })
        };
        let expected = |name: &str| number(condition.expected_values(), name).unwrap();
        let found = |name: &str| number(condition.found_values(), name).unwrap();
        let is_satisfied = match condition.condition_type() {
            ConditionType::Count => found("count") >= expected("gte"),
            ConditionType::Sum => found("sum") >= expected("gte"),
            ConditionType::Time => {
                found("min_ms") >= expected("min_ms") && found("max_ms") <= expected("max_ms")
            }
            ConditionType::Events | ConditionType::Same => !condition.found_values().is_empty(),
            _ => continue,
        };
        assert!(is_satisfied, "{condition:?}");
        checked += 1;
    }
    checked
}

#[test]
fn each_result_is_explained_with_its_events() {
    let topology = "{ undirected: [on], links: [[a, on, b], [b, on, c], [c, on, d]], \
                    groups: { line: { l1: [a, b], l2: [b, c], l3: [d] } } }";
    let rules = RuleSet::from_yaml(RESULTS).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let mut seed: u64 = 7;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut results = [0; 3];
    for _ in 0..60 {
        let events: Vec<Event> = (0..14)
            .map(|i| {
                let kind = ["job", "error", "error"][random(3) as usize];
                let entity = ["a", "b", "c", "d"][random(4) as usize];
                event(&format!(
                    "e{i} {} {kind} {entity} load={}",
                    random(20),
                    random(6)
                ))
            })
            .collect();
        let as_of = Timestamp::from_millis(12 * 60_000);
        let report = correlator.run(events.clone(), as_of).unwrap();
        let explainer = correlator.explainer(events.clone(), as_of).unwrap();
        for created in report.created() {
            let explanation = explainer.explain_result(created.event().id()).unwrap();
            assert_eq!(explanation.result(), Some(created.event().id()));
            assert_eq!(
                (
                    explanation.rule(),
                    explanation.events(),
                    explanation.until()
                ),
                (created.rule(), created.events(), None)
            );
            assert!(explanation.is_match() && explanation.selects_events());
            results[0] += check_values(&explanation);
        }
        for provisional in report.provisional() {
            let explanation = explainer.explain_result(provisional.event().id()).unwrap();
            assert_eq!(
                (
                    explanation.rule(),
                    explanation.events(),
                    explanation.until()
                ),
                (
                    provisional.rule(),
                    provisional.events(),
                    Some(provisional.until())
                )
            );
            assert!(explanation.is_match());
            results[1] += check_values(&explanation);
        }
        for event in &events {
            for rule in ["failed", "silent", "other", "far"] {
                let explanation = explainer.explain(rule, &[event.id()]).unwrap();
                assert_eq!((explanation.result(), explanation.until()), (None, None));
                results[2] += check_values(&explanation);
            }
        }
        for id in ["e1", "x", "again#x", ""] {
            assert_eq!(
                explainer.explain_result(id).unwrap_err(),
                ExplainError::UnknownResult(id.to_owned())
            );
        }
    }
    assert!(results.iter().all(|&checked| checked > 100), "{results:?}");
}

#[cfg(feature = "serde")]
#[test]
fn the_values_name_functions_previous_rules_and_exceptions() {
    use serde_json::json;
    let functions = chainette::Functions::new().with("never", |_| false);
    let rules = "
exceptions: [{ rules: [first], entities: [x], reason: test machine }]
rules:
  - first_match:
      - id: first
        events: [{ as: j, kind: job }, { as: e, kind: error }]
        relate: [{ same: entity, of: [j, e] }]
        time: [{ from: j, to: e, max: 10m }]
        emit: { kind: failed_job, entity: j }
      - id: second
        events: [{ as: j, kind: job, value: { load: { gte: 5 } } }]
        emit: { kind: large_job, entity: j }
      - { id: third, events: [{ as: j, kind: job }], emit: { kind: other_job, entity: j } }
  - id: function
    events: [{ as: j, kind: job }, { as: e, kind: error, count: { gte: 1 } }]
    relate: [{ function: never, of: [j, e] }]
    time: [{ from: j, to: e, max: 10m }]
    emit: { kind: never, entity: j }
";
    let rules = RuleSet::from_yaml_with(rules, functions).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let events = ["a 0 job x", "e 4 error x", "b 1 job y load=5", "c 20 job z"].map(event);
    let as_of = Timestamp::from_millis(20 * 60_000);
    let explainer = correlator.explainer(events, as_of).unwrap();
    for (rule, ids, name, entries, expected, found) in [
        (
            "first",
            &["a"][..],
            "exceptions",
            json!(["j"]),
            json!({}),
            json!({ "reason": "test machine" }),
        ),
        (
            "third",
            &["a"],
            "first_match",
            json!(["j"]),
            json!({}),
            json!({ "rule": "first" }),
        ),
        (
            "third",
            &["b"],
            "first_match",
            json!(["j"]),
            json!({}),
            json!({ "rule": "second", "result": "second#b" }),
        ),
        (
            "third",
            &["c"],
            "first_match",
            json!(["j"]),
            json!({}),
            json!({ "until": "1970-01-01T00:30:00Z" }),
        ),
        (
            "function",
            &["a", "e"],
            "function",
            json!(["j", "e"]),
            json!({ "name": "never" }),
            json!({ "rejected": [["a", "e"]] }),
        ),
    ] {
        let explanation = explainer.explain(rule, ids).unwrap();
        let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
        assert_eq!(failed["type"], name);
        assert_eq!(failed["entries"], entries);
        assert_eq!((&failed["expected"], &failed["found"]), (&expected, &found));
    }
}

#[test]
fn satisfied_conditions_contain_the_events_of_a_combination() {
    let rules = "
rules:
  - id: stuck
    events:
      - { as: s, kind: start }
      - { as: f, kind: error, count: { gte: 3 }, sum: { load: { gte: 5 } } }
      - { as: c, kind: end, count: 0 }
    relate: [{ same: entity, of: [s, f, c] }]
    time: [{ from: s, to: f, max: 1h }, { from: s, to: c, max: 1h }]
    emit: { kind: stuck, entity: s }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    let events = [
        "s 0 start x",
        "1 1 error x load=2",
        "2 2 error x load=2",
        "3 3 error x load=2",
        "c 9 end x",
    ];
    let as_of = Timestamp::from_millis(3 * 3_600_000);
    let explainer = correlator.explainer(events.map(event), as_of).unwrap();
    let explanation = explainer.explain("stuck", &["2"]).unwrap();
    let conditions = explanation.conditions().iter();
    let found: Vec<_> = conditions
        .map(|condition| condition.found().unwrap())
        .collect();
    assert_eq!(found, ["s", "2", "2m", "`x`", "3 events", "6", "c"]);
    assert!(explanation.events().is_empty());
}

#[test]
fn an_explanation_names_a_disabled_rule_and_the_period() {
    let topology = "{ origins: [noc], links: [[noc, feeds, x], [noc, feeds, y], [noc, feeds, z]] }";
    let valid = "valid: { from: 1970-01-01T00:10:00Z, until: 1970-01-01T00:20:00Z }";
    let rules = format!(
        "
exceptions: [{{ entities: [z], reason: test }}]
rules:
  - {{ id: off, enabled: false, events: [{{ as: j, kind: job }}], emit: {{ kind: o, entity: j }} }}
  - {{ id: job, {valid}, events: [{{ as: j, kind: job }}], emit: {{ kind: p, entity: j }} }}
  - id: down
    {valid}
    events:
      - {{ as: d, kind: device_down, silent: allowed }}
      - {{ as: u, kind: unreachable, count: {{ gte: 1 }} }}
    relate: [{{ cut_off: feeds, from: d, to: u }}]
    time: [{{ from: d, to: u, max: 5m }}]
    cause: d
"
    );
    let rules = RuleSet::from_yaml(&rules).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let events = [
        "a 9 job x",
        "b 10 job x",
        "u 9 unreachable x",
        "v 12 unreachable y",
        "later-u 13 unreachable x",
        "later-v 14 unreachable y",
        "w 12 unreachable z",
        "later-w 14 unreachable z",
    ];
    let as_of = Timestamp::from_millis(3_600_000);
    let explainer = correlator.explainer(events.map(event), as_of).unwrap();
    let error = explainer.explain("off", &["a"]).unwrap_err();
    assert_eq!(error, ExplainError::Disabled("off".to_owned()));
    assert_eq!(error.to_string(), "rule `off` is disabled");
    assert_eq!(explainer.disabled()[0].rule(), "off");

    let period = "in the period of the rule, from 1970-01-01T00:10:00Z until 1970-01-01T00:20:00Z";
    let of_period = |explanation: &Explanation| {
        let mut conditions = explanation.conditions().iter();
        let condition = conditions
            .find(|one| one.requirement().contains("period"))
            .unwrap();
        (
            condition.requirement().to_owned(),
            condition.found().unwrap().to_owned(),
            explanation.is_match(),
        )
    };
    for (id, time, is_match) in [("a", "09", false), ("b", "10", true)] {
        let explanation = explainer.explain("job", &[id]).unwrap();
        let found = format!("{id}: 1970-01-01T00:{time}:00Z");
        assert_eq!(
            of_period(&explanation),
            (format!("`j` occurs {period}"), found, is_match)
        );
        assert_eq!(explanation.failed().is_none(), is_match);
    }
    for (entity, given, first, is_match) in [
        ("x", "u", "u: 1970-01-01T00:09:00Z", false),
        ("y", "v", "v: 1970-01-01T00:12:00Z", true),
        ("z", "later-w", "w: 1970-01-01T00:12:00Z", false),
    ] {
        let explanation = explainer.explain_silent("down", entity, &[given]).unwrap();
        let requirement = format!("the first event that `d` explains occurs {period}");
        assert_eq!(
            of_period(&explanation),
            (requirement, first.to_owned(), is_match)
        );
    }
}

#[cfg(feature = "serde")]
#[test]
fn the_values_contain_the_period_and_the_time_of_the_event() {
    use serde_json::json;
    let rules = "
rules:
  - id: job
    valid: { until: 1970-01-01T00:20:00Z }
    events: [{ as: j, kind: job }]
    emit: { kind: p, entity: j }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    let as_of = Timestamp::from_millis(3_600_000);
    let explainer = correlator.explainer([event("a 20 job x")], as_of).unwrap();
    let explanation = explainer.explain("job", &["a"]).unwrap();
    let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
    assert_eq!(
        (&failed["type"], &failed["entries"]),
        (&json!("valid"), &json!(["j"]))
    );
    assert_eq!(
        failed["expected"],
        json!({ "until": "1970-01-01T00:20:00Z" })
    );
    assert_eq!(
        failed["found"],
        json!({ "values": { "a": "1970-01-01T00:20:00Z" } })
    );
}

#[test]
fn an_explanation_names_the_match_that_contains_the_event() {
    let rules = "
exceptions: [{ entities: [z], reason: test }]
rules:
  - id: run
    events: [{ as: s, kind: started }, { as: e, kind: completed, once: true }]
    relate: [{ same: entity, of: [s, e] }]
    time: [{ from: s, to: e, max: 1h }]
    emit: { kind: job_run, entity: s }
  - id: cause
    events: [{ as: s, kind: started, once: true }, { as: e, kind: completed, once: true }]
    relate: [{ same: entity, of: [s, e] }]
    time: [{ from: s, to: e, max: 1h }]
    cause: s
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    let events = [
        "a 0 started x",
        "b 1 started x",
        "c 2 completed x",
        "k 0 started z",
        "l 1 started z",
        "m 2 completed z",
    ];
    let as_of = Timestamp::from_millis(7_200_000);
    let explainer = correlator.explainer(events.map(event), as_of).unwrap();
    assert!(explainer.explain("run", &["b", "c"]).unwrap().is_match());
    assert!(explainer.explain("run", &["c"]).unwrap().is_match());
    assert!(explainer.explain_result("run#b+c").unwrap().is_match());
    assert!(explainer.explain("cause", &["b", "c"]).unwrap().is_match());
    let by_event = "no other match of the rule contains the event of `e`";
    let by_both = "no other match of the rule contains the event of `s` or `e`";
    for (rule, ids, requirement, found) in [
        ("run", ["a", "c"], by_event, "the result run#b+c contains c"),
        (
            "run",
            ["k", "m"],
            by_event,
            "the match with l, m contains m",
        ),
        (
            "cause",
            ["a", "c"],
            by_both,
            "the match with b, c contains c",
        ),
    ] {
        let explanation = explainer.explain(rule, &ids).unwrap();
        let failed = explanation.failed().unwrap();
        assert_eq!(
            (failed.requirement(), failed.found()),
            (requirement, Some(found))
        );
    }
    let failed = explainer.explain("run", &["l", "m"]).unwrap();
    let failed = failed.failed().unwrap().found().unwrap().to_owned();
    assert_eq!(failed, "the exception `test` applies");
}

#[cfg(feature = "serde")]
#[test]
fn the_values_contain_the_match_that_contains_the_event() {
    use serde_json::json;
    let rules = "
rules:
  - id: run
    events: [{ as: s, kind: started }, { as: e, kind: completed, once: true }]
    time: [{ from: s, to: e, max: 1h }]
    emit: { kind: job_run, entity: s }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let events = ["a 0 started x", "b 1 started x", "c 2 completed x"].map(event);
    let as_of = Timestamp::from_millis(7_200_000);
    let correlator = correlator.unwrap();
    let explainer = correlator.explainer(events, as_of).unwrap();
    let explanation = explainer.explain("run", &["a"]).unwrap();
    let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
    assert_eq!(
        (&failed["type"], &failed["entries"]),
        (&json!("once"), &json!(["e"]))
    );
    assert_eq!(failed["expected"], json!({}));
    assert_eq!(
        failed["found"],
        json!({ "events": ["b", "c"], "result": "run#b+c" })
    );
}

/// An explanation of two events matches if a created event contains both.
#[test]
fn an_explanation_agrees_with_the_results_with_once() {
    let rules = "
rules:
  - first_match:
      - id: first
        events: [{ as: a, kind: a, once: true }, { as: b, kind: b, once: true }]
        relate: [{ same: entity, of: [a, b] }]
        time: [{ from: a, to: b, min: -4m, max: 4m }]
        emit: { kind: m, entity: a }
      - id: second
        events: [{ as: a, kind: a }, { as: b, kinds: [a, b], once: true }]
        time: [{ from: a, to: b, max: 5m }]
        emit: { kind: n, entity: a }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    let mut seed: u64 = 31;
    let mut random = |limit: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % limit
    };
    let mut matched = [0; 2];
    for _ in 0..40 {
        let line = |i| {
            let kind = ["a", "b"][random(2) as usize];
            event(&format!("e{i} {} {kind} x{}", random(12), random(2)))
        };
        let events: Vec<Event> = (0..9).map(line).collect();
        for as_of in [8, 60] {
            let as_of = Timestamp::from_millis(as_of * 60_000);
            let known = events.iter().filter(|event| event.at() <= as_of);
            let known: Vec<Event> = known.cloned().collect();
            let report = correlator.run(known.clone(), as_of).unwrap();
            let explainer = correlator.explainer(known.clone(), as_of).unwrap();
            for (number, rule) in ["first", "second"].into_iter().enumerate() {
                for one in &known {
                    for other in &known {
                        let ids = [one.id(), other.id()];
                        let mut created = report.created().iter();
                        let is_found = created.any(|created| {
                            let mut of = ids.iter();
                            let contains = |id: &&str| {
                                created.events().values().flatten().any(|event| event == id)
                            };
                            created.rule() == rule && of.all(contains)
                        });
                        let explanation = explainer.explain(rule, &ids).unwrap();
                        assert_eq!(explanation.is_match(), is_found, "{ids:?} {explanation:?}");
                        matched[number] += usize::from(is_found);
                    }
                }
            }
        }
    }
    assert!(matched.iter().all(|&matched| matched > 100), "{matched:?}");
}

/// `s` has a result of the previous rule, and `t` is part of the result with `c`.
#[test]
fn an_explanation_distinguishes_once_and_first_match() {
    let rules = "
rules:
  - first_match:
      - { id: first, events: [{ as: a, kind: k }], emit: { kind: m, entity: a } }
      - id: second
        events: [{ as: a, kinds: [a, k], once: true }, { as: b, kind: b }]
        time: [{ from: a, to: b, max: 9m }]
        emit: { kind: n, entity: a }
";
    let correlator = Correlator::new(RuleSet::from_yaml(rules).unwrap(), Topology::default());
    let correlator = correlator.unwrap();
    let events = ["s 0 k x", "t 1 a y", "c 2 b z", "d 3 b z"].map(event);
    let as_of = Timestamp::from_millis(3_600_000);
    let explainer = correlator.explainer(events, as_of).unwrap();
    let found = |ids: &[&str]| {
        let explanation = explainer.explain("second", ids).unwrap();
        explanation.failed().unwrap().found().unwrap().to_owned()
    };
    let used = "the result second#t+c contains t";
    assert_eq!(found(&["t", "d"]), used);
    assert_eq!(found(&["d"]), used);
    assert_eq!(found(&["s", "d"]), "rule `first` has the result first#s");
}

#[test]
fn an_explanation_contains_both_compared_values() {
    let rules = "
rules:
  - id: r
    events: [{ as: p, kind: paid }, { as: b, kind: refund, count: { gte: 1 } }]
    relate: [{ value: load, of: b, gt: { value: cost, of: p } }]
    time: [{ from: p, to: b, max: 10m }]
    emit: { kind: z, entity: p }
  - id: absent
    events: [{ as: p, kind: paid }, { as: b, kind: refund, count: 0 }]
    relate: [{ value: load, of: b, gt: { value: cost, of: p } }]
    time: [{ from: p, to: b, max: 10m }]
    emit: { kind: y, entity: p }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = [
        "1 0 paid x cost=5",
        "2 1 refund x load=5",
        "3 2 refund x load=8",
        "4 3 refund x load=1",
        "5 4 refund x",
        "6 50 paid x",
        "7 80 paid x cost=5",
        "8 81 refund x load=2",
    ];
    let as_of = Timestamp::from_millis(200 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    let explain = |rule: &str, events: &[&str]| {
        let explanation = explainer.explain(rule, events).unwrap();
        let mut conditions = explanation.conditions().iter();
        let condition = conditions
            .find(|condition| condition.condition_type() == ConditionType::Value)
            .unwrap();
        assert_eq!(condition.requirement(), "`load` of `b` > `cost` of `p`");
        assert_eq!(condition.patterns(), ["b", "p"]);
        let found = condition.found().unwrap_or_default().to_owned();
        (explanation.is_match(), condition.state(), found)
    };
    use ConditionState::{Failed, Satisfied};
    let text = str::to_owned;
    assert_eq!(
        explain("r", &["1", "3"]),
        (true, Satisfied, text("3: `8`, 1: `5`"))
    );
    assert_eq!(
        explain("r", &["1", "2"]),
        (false, Failed, text("2: `5`, 1: `5`"))
    );
    assert_eq!(
        explain("r", &["1", "2", "3"]),
        (false, Failed, text("2: `5`, 3: `8`, 1: `5`"))
    );
    assert_eq!(
        explain("r", &["1", "3", "4", "5"]),
        (false, Failed, text("3: `8`, 4: `1`, 5: none, 1: `5`"))
    );
    assert_eq!(explain("absent", &["6"]), (false, Failed, text("6: none")));
    assert_eq!(explain("absent", &["7"]), (true, Satisfied, text("7: `5`")));
    let explanation = explainer.explain("absent", &["1"]).unwrap();
    let failed = explanation.failed().unwrap();
    assert_eq!(failed.condition_type(), ConditionType::Absent);
    assert_eq!(failed.found(), Some("3"));
}

#[test]
fn an_explanation_contains_the_compared_sum() {
    let rules = "
rules:
  - id: r
    events: [{ as: i, kind: invoice }, { as: p, kind: paid, count: { gte: 1 } }]
    relate:
      - { sum: load, of: p, lt: { value: cost, of: i } }
      - { same: order, of: [i, p] }
    time: [{ from: i, to: p, max: 30m }]
    emit: { kind: underpaid, entity: i }
  - id: open
    events:
      - { as: i, kind: invoice }
      - { as: p, kind: paid, count: { gte: 1 } }
      - { as: c, kind: cancelled, count: 0 }
    relate:
      - { same: order, of: [i, p, c] }
      - { sum: load, of: p, lt: { value: cost, of: i } }
    time: [{ from: i, to: p, max: 30m }, { from: i, to: c, max: 30m }]
    emit: { kind: open, entity: i }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = [
        "1 0 invoice x order=a cost=10",
        "2 1 paid x order=a load=6.1",
        "3 2 paid x order=a load=0.2",
        "4 0 invoice x order=b cost=10",
        "5 1 paid x order=b load=6",
        "6 2 paid x order=b load=4",
        "7 0 invoice x order=c",
        "8 1 paid x order=c load=6",
        "9 20 invoice x order=d cost=10",
        "10 21 paid x order=d load=6",
        "11 3 cancelled x order=a",
    ];
    let as_of = Timestamp::from_millis(40 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    let explain = |events: &[&str]| {
        let explanation = explainer.explain("r", events).unwrap();
        let condition = explanation.conditions().last().unwrap();
        assert_eq!(condition.condition_type(), ConditionType::Sum);
        assert_eq!(
            condition.requirement(),
            "the sum of `load` of `p` < `cost` of `i`"
        );
        assert_eq!(condition.patterns(), ["p", "i"]);
        let found = condition.found().unwrap_or_default().to_owned();
        (explanation.is_match(), condition.state(), found)
    };
    use ConditionState::{Failed, Satisfied};
    let text = str::to_owned;
    for events in [&["1", "2"][..], &["3"], &["1", "2", "3"]] {
        let found = text("the sum is 6.3, 1: `10`");
        assert_eq!(explain(events), (true, Satisfied, found));
    }
    let found = text("the sum is 10, 4: `10`");
    assert_eq!(explain(&["4", "5"]), (false, Failed, found));
    let found = text("the sum is 6, 7: none");
    assert_eq!(explain(&["7"]), (false, Failed, found));
    let found = text(
        "the sum is decided at 1970-01-01T00:50:00Z, after the end of the events at \
         1970-01-01T00:40:00Z",
    );
    assert_eq!(explain(&["10"]), (false, Failed, found));

    let explanation = explainer.explain("open", &["1", "2"]).unwrap();
    assert_eq!(
        explanation.failed().unwrap().condition_type(),
        ConditionType::Absent
    );
    let mut conditions = explanation.conditions().iter();
    let sum = conditions
        .find(|condition| condition.condition_type() == ConditionType::Sum)
        .unwrap();
    assert_eq!(sum.found(), Some("the sum is 6.3, 1: `10`"));
}

#[test]
fn an_explanation_contains_the_tolerance() {
    let rule = |id: &str, relation: &str| {
        format!(
            "
  - id: {id}
    events: [{{ as: p, kind: paid }}, {{ as: b, kind: refund, count: {{ gte: 1 }} }}]
    relate: [{{ {relation} }}]
    time: [{{ from: p, to: b, max: 10m }}]
    emit: {{ kind: {id}, entity: p }}"
        )
    };
    let other = "{ value: cost, of: p }";
    let rules = [
        rule(
            "one",
            &format!("value: load, of: b, gt: {other}, tolerance: 1.5"),
        ),
        rule(
            "percent",
            &format!("value: load, of: b, lt: {other}, tolerance_percent: 2"),
        ),
        rule(
            "sum",
            &format!("sum: load, of: b, gt: {other}, tolerance: 3"),
        ),
    ];
    let rules = RuleSet::from_yaml(&format!("rules:{}", rules.concat())).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = [
        "1 0 paid x cost=5",
        "2 1 refund x load=6.5",
        "3 2 refund x load=7",
    ];
    let as_of = Timestamp::from_millis(200 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    for (rule, event, is_match, requirement, found) in [
        (
            "one",
            "3",
            true,
            "`load` of `b` > `cost` of `p` by more than 1.5",
            "3: `7`, 1: `5`",
        ),
        (
            "one",
            "2",
            false,
            "`load` of `b` > `cost` of `p` by more than 1.5",
            "2: `6.5`, 1: `5`",
        ),
        (
            "percent",
            "3",
            false,
            "`load` of `b` < `cost` of `p` by more than 2%",
            "3: `7`, 1: `5`",
        ),
        (
            "sum",
            "3",
            true,
            "the sum of `load` of `b` > `cost` of `p` by more than 3",
            "the sum is 13.5, 1: `5`",
        ),
    ] {
        let explanation = explainer.explain(rule, &["1", event]).unwrap();
        assert_eq!(explanation.is_match(), is_match, "{rule} {event}");
        let condition = explanation.conditions().last().unwrap();
        assert_eq!(condition.requirement(), requirement);
        assert_eq!(condition.found(), Some(found));
    }
}

#[cfg(feature = "serde")]
#[test]
fn the_values_of_a_compared_sum_have_the_form_of_the_rule() {
    use serde_json::json;
    let rules = "
rules:
  - id: r
    events: [{ as: p, kind: paid }, { as: b, kind: refund, count: { gte: 1 } }]
    relate: [{ sum: load, of: b, lte: { value: cost, of: p } }]
    time: [{ from: p, to: b, max: 10m }]
    emit: { kind: z, entity: p }
  - id: tolerance
    events: [{ as: p, kind: paid }, { as: b, kind: refund, count: { gte: 1 } }]
    relate: [{ sum: load, of: b, lt: { value: cost, of: p }, tolerance_percent: 2.5 }]
    time: [{ from: p, to: b, max: 10m }]
    emit: { kind: y, entity: p }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = [
        "1 0 paid x cost=5",
        "2 1 refund x load=3",
        "3 1 refund x load=4",
    ];
    let as_of = Timestamp::from_millis(200 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    let explanation = explainer.explain("r", &["1"]).unwrap();
    let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
    assert_eq!(failed["type"], "sum");
    assert_eq!(failed["entries"], json!(["b", "p"]));
    let expected = json!({
        "value": "load", "of": "b", "lte": { "value": "cost", "of": "p" }
    });
    assert_eq!(failed["expected"], expected);
    let found = json!({ "sum": 7.0, "values": { "1": [5.0] } });
    assert_eq!(failed["found"], found);
    let explanation = explainer.explain("tolerance", &["1"]).unwrap();
    let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
    let expected = json!({
        "value": "load", "of": "b", "lt": { "value": "cost", "of": "p" }, "tolerance_percent": 2.5
    });
    assert_eq!(failed["expected"], expected);
}

#[cfg(feature = "serde")]
#[test]
fn the_values_of_a_comparison_have_the_form_of_the_rule() {
    use serde_json::json;
    let rules = "
rules:
  - id: r
    events: [{ as: p, kind: paid }, { as: b, kind: refund }]
    relate: [{ value: load, of: b, lte: { value: cost, of: p } }]
    time: [{ from: p, to: b, max: 10m }]
    emit: { kind: z, entity: p }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::default()).unwrap();
    let lines = ["1 0 paid x cost=5", "2 1 refund x load=8", "3 1 refund x"];
    let as_of = Timestamp::from_millis(200 * 60_000);
    let explainer = correlator.explainer(lines.map(event), as_of).unwrap();
    for (events, values) in [
        (["1", "2"], json!({ "1": [5.0], "2": [8.0] })),
        (["1", "3"], json!({ "1": [5.0], "3": [] })),
    ] {
        let explanation = explainer.explain("r", &events).unwrap();
        let failed = serde_json::to_value(explanation.failed().unwrap()).unwrap();
        assert_eq!(failed["type"], "value");
        assert_eq!(failed["entries"], json!(["b", "p"]));
        let expected = json!({
            "value": "load", "of": "b", "lte": { "value": "cost", "of": "p" }
        });
        assert_eq!(failed["expected"], expected);
        assert_eq!(failed["found"], json!({ "values": values }));
    }
}

/// The events, the rule, the entity without an event, the given ids, the found entities and the
/// result.
type PercentCase<'a> = (
    &'a [&'a str],
    &'a str,
    Option<&'a str>,
    &'a [&'a str],
    &'a str,
    bool,
);

#[test]
fn an_explanation_contains_the_reached_percentage() {
    let topology = "
links: [[p, feeds, a], [p, feeds, b], [p, feeds, c], [q, feeds, d], [q, feeds, e], [q, feeds, f], [q, feeds, g]]
groups: { line: { one: [a, b, c], two: [c, d, e, f, g] } }
";
    let rules = "
rules:
  - id: stops
    events:
      - { as: d, kind: drop, silent: allowed }
      - { as: s, kind: stop, count: { gte: 1 } }
    relate: [{ linked: feeds, from: d, to: s, min_percent: 60 }]
    time: [{ from: d, to: s, max: 10m }]
    cause: d
  - id: hot
    events: [{ as: h, kind: hot, count: { gte: 1 }, span: 2m }]
    relate: [{ same: { group: line }, of: [h], min_percent: 60 }]
    emit: { kind: line_hot, entity: h }
";
    let rules = RuleSet::from_yaml(rules).unwrap();
    let correlator = Correlator::new(rules, Topology::from_yaml(topology).unwrap()).unwrap();
    let linked =
        "`s` occurs at 60 percent or more of the entities that are linked to `d` by `feeds`";
    let group = "`h` occurs at 60 percent or more of the members of the group `line`";
    let (stops, hot) = ("stops", "hot");
    let cases: [PercentCase<'_>; 8] = [
        (
            &["x 0 drop p", "1 1 stop a", "2 2 stop b"],
            stops,
            None,
            &["x"],
            "2 of 3 entities",
            true,
        ),
        (
            &["x 0 drop p", "1 1 stop a", "2 2 stop a"],
            stops,
            None,
            &["x"],
            "at most 1 of 3 entities",
            false,
        ),
        (
            &["x 0 drop q", "1 1 stop d", "2 2 stop e", "3 11 stop f"],
            stops,
            None,
            &["x"],
            "at most 2 of 4 entities",
            false,
        ),
        (
            &["1 1 stop d", "2 2 stop e"],
            stops,
            Some("q"),
            &["1"],
            "at most 2 of 4 entities",
            false,
        ),
        (
            &["1 1 stop d", "2 2 stop e", "3 2 stop g"],
            stops,
            Some("q"),
            &["1"],
            "3 of 4 entities",
            true,
        ),
        (
            &["1 0 hot d", "2 1 hot e", "3 4 hot f", "4 9 hot c"],
            hot,
            None,
            &[],
            "at most 2 of 5 entities",
            false,
        ),
        (
            &["1 0 hot a", "2 1 hot c"],
            hot,
            None,
            &["2"],
            "2 of 3 entities",
            true,
        ),
        (
            &["1 0 hot c"],
            hot,
            None,
            &["1"],
            "at most 1 of 3 entities",
            false,
        ),
    ];
    for (events, rule, silent, ids, expected, is_match) in cases {
        let as_of = Timestamp::from_millis(3_600_000);
        let read = events.iter().map(|line| event(line));
        let explainer = correlator.explainer(read, as_of).unwrap();
        let explanation = match silent {
            Some(entity) => explainer.explain_silent(rule, entity, ids),
            None => explainer.explain(rule, ids),
        };
        let explanation = explanation.unwrap();
        let mut conditions = explanation.conditions().iter();
        let of_type =
            |one: &&chainette::Condition| one.condition_type() == ConditionType::MinPercent;
        let condition = conditions.find(of_type).unwrap();
        let requirement = if rule == "hot" { group } else { linked };
        assert_eq!(condition.requirement(), requirement);
        assert_eq!(condition.found(), Some(expected), "{events:?}");
        assert_eq!(explanation.is_match(), is_match, "{events:?}");
    }
}
