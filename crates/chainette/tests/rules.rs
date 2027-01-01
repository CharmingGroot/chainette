use chainette::{
    Count, Event, EventSum, EventValue, Field, Functions, Limit, Number, Outcome, Pattern, Peers,
    Relation, Rule, RuleProblem, RuleSet, TimeLimit, TimeSpan, Tolerance, Topology, Value, Weight,
};

const TEN_MINUTES: TimeSpan = TimeSpan::from_mins(10);

fn problems(rule: Rule) -> Vec<RuleProblem> {
    match RuleSet::builder().rule(rule).build() {
        Ok(_) => Vec::new(),
        Err(errors) => errors
            .into_iter()
            .map(|error| error.problem().clone())
            .collect(),
    }
}

/// `a` causes `b` within ten minutes. Every test changes one part of it.
fn pair(a: Pattern, b: Pattern) -> Rule {
    Rule::new("pair", Outcome::cause("a"))
        .event(a)
        .event(b)
        .time(TimeLimit::new("a", "b", TEN_MINUTES))
}

fn a() -> Pattern {
    Pattern::one("a").kind("first")
}

fn many() -> Pattern {
    Pattern::many("b", Count::at_least(1)).kind("second")
}

fn b() -> Pattern {
    Pattern::one("b").kind("second")
}

fn alone(pattern: Pattern) -> Rule {
    Rule::new("alone", Outcome::emit("found", "a")).event(pattern)
}

fn emitting(id: &str, uses: &str, creates: &str) -> Rule {
    Rule::new(id, Outcome::emit(creates, "a")).event(Pattern::one("a").kind(uses))
}

fn empty(key: &'static str, event: Option<&str>) -> RuleProblem {
    let event = event.map(str::to_owned);
    RuleProblem::EmptyName { key, event }
}

#[test]
fn accepts_rules_of_different_domains() {
    let rules = RuleSet::builder()
        .context("batch_start")
        .rule(
            Rule::new("silent-device-cuts-off", Outcome::cause("device"))
                .with_version(3)
                .event(Pattern::one("device").kind("device_down").or_silent())
                .event(Pattern::many("lost", Count::at_least(1)).kind("unreachable"))
                .relate(Relation::cut_off("connected", "device", "lost"))
                .time(TimeLimit::new("device", "lost", TEN_MINUTES).min(TimeSpan::from_mins(-1))),
        )
        .rule(
            Rule::new(
                "disk-peak-without-batch",
                Outcome::emit("unplanned", "peak"),
            )
            .event(Pattern::one("peak").kind("disk_peak"))
            .event(Pattern::none("batch").kind("batch_start"))
            .relate(Relation::same(Field::Entity, ["batch", "peak"]))
            .time(TimeLimit::new("batch", "peak", TimeSpan::from_mins(30))),
        )
        .rule(
            Rule::new(
                "many-login-failures",
                Outcome::emit("login_burst", "failure").keep("source"),
            )
            .event(
                Pattern::many("failure", Count::at_least(5).within(TimeSpan::from_mins(5)))
                    .kind("login_failure"),
            )
            .relate(Relation::same(Field::value("source"), ["failure"])),
        )
        .rule(
            Rule::new("two-machines-of-a-line", Outcome::emit("line_hot", "hot"))
                .event(
                    Pattern::many(
                        "hot",
                        Count::at_least(2)
                            .distinct(Field::Entity)
                            .within(TEN_MINUTES),
                    )
                    .kind("temperature")
                    .limit(Limit::on("celsius").gte(80.0)),
                )
                .relate(Relation::same(Field::group("line"), ["hot"])),
        )
        .build()
        .unwrap();
    assert_eq!(rules.rules().len(), 4);
    assert!(rules.is_context("batch_start") && !rules.is_context("disk_peak"));

    let topology = Topology::builder()
        .undirected("connected")
        .origin("noc")
        .link("switch", "connected", "noc")
        .member("line", "line-1", "press")
        .build()
        .unwrap();
    assert_eq!(rules.check_topology(&topology), Ok(()));
}

#[test]
fn rules_are_sorted_by_dependency() {
    let ids = |rules: Vec<Rule>| {
        let set = rules
            .into_iter()
            .fold(RuleSet::builder(), |set, rule| set.rule(rule))
            .build()
            .unwrap();
        set.rules()
            .iter()
            .map(|rule| rule.id().to_owned())
            .collect::<Vec<_>>()
    };
    let rules = vec![
        emitting("a-last", "y", "z"),
        emitting("b-middle", "x", "y"),
        emitting("d-first", "raw", "x"),
        emitting("c-free", "raw", "other"),
    ];
    let expected = ["c-free", "d-first", "b-middle", "a-last"];
    assert_eq!(ids(rules.clone()), expected);
    assert_eq!(ids(rules.into_iter().rev().collect()), expected);
}

#[test]
fn rejects_circular_dependencies() {
    let errors = RuleSet::builder()
        .rule(emitting("one", "z", "x"))
        .rule(emitting("two", "x", "y"))
        .rule(emitting("three", "y", "z"))
        .rule(emitting("after", "z", "end"))
        .build()
        .unwrap_err();
    assert_eq!(errors.as_slice()[0].rule(), Some("one"));
    assert_eq!(errors.as_slice().len(), 1);
    assert_eq!(
        *errors.as_slice()[0].problem(),
        RuleProblem::Cycle(vec!["one".into(), "three".into(), "two".into()])
    );
    assert!(
        errors
            .to_string()
            .ends_with("`one` uses `three` uses `two` uses `one`")
    );

    assert_eq!(
        problems(emitting("self", "x", "x")),
        [RuleProblem::Cycle(vec!["self".into()])]
    );
}

#[test]
fn rejects_a_repeated_id() {
    let errors = RuleSet::builder()
        .rule(emitting("same", "x", "y"))
        .rule(emitting("same", "p", "q"))
        .build()
        .unwrap_err();
    assert_eq!(errors.as_slice().len(), 1);
    assert_eq!(*errors.as_slice()[0].problem(), RuleProblem::DuplicateId);
}

#[test]
fn reports_the_errors_of_every_rule() {
    let errors = RuleSet::builder()
        .rule(alone(Pattern::one("a")))
        .rule(pair(a(), b()).relate(Relation::linked("uses", "a", "c")))
        .build()
        .unwrap_err();
    let rules: Vec<&str> = errors.as_slice().iter().filter_map(|e| e.rule()).collect();
    assert_eq!(rules, ["alone", "pair"]);
    assert_eq!(
        errors.to_string(),
        "rule `alone`: event `a` has neither a kind nor a tag\n\
         rule `pair`: no event is named `c`"
    );
}

#[test]
fn each_invalid_rule_has_a_specific_problem() {
    use RuleProblem::*;
    let name = |name: &str| name.to_owned();
    let hour = TimeSpan::from_hours(1);
    let burst = |count: Count| alone(Pattern::many("a", count).kind("first"));
    let limited = |limit: Limit| alone(a().limit(limit));
    let impossible = |value: &str| {
        vec![ImpossibleLimit {
            event: "a".into(),
            value: value.into(),
        }]
    };
    let invalid_sum = || {
        vec![InvalidSum {
            event: "a".into(),
            value: "x".into(),
        }]
    };
    let compared = |peers: Peers| limited(Limit::on("x").peers(peers));
    let invalid_peers = || {
        vec![InvalidPeers {
            event: "a".into(),
            value: "x".into(),
        }]
    };
    let cases = [
        ("valid", pair(a(), b()), vec![]),
        ("peers", compared(Peers::new("g", 1, hour).gte(2.0)), vec![]),
        (
            "peers of an empty group",
            compared(Peers::new("", 1, hour).gte(2.0)),
            vec![empty("peers", Some("a"))],
        ),
        (
            "peers without a member",
            compared(Peers::new("g", 0, hour).gte(2.0)),
            invalid_peers(),
        ),
        (
            "peers without a time",
            compared(Peers::new("g", 1, TimeSpan::ZERO).gte(2.0)),
            invalid_peers(),
        ),
        (
            "peers without a ratio",
            compared(Peers::new("g", 1, hour)),
            invalid_peers(),
        ),
        (
            "peers with a ratio of zero",
            compared(Peers::new("g", 1, hour).gt(0.0)),
            invalid_peers(),
        ),
        (
            "peers with a negative ratio",
            compared(Peers::new("g", 1, hour).gt(1.0).lt(-1.0)),
            invalid_peers(),
        ),
        (
            "peers with an infinite ratio",
            compared(Peers::new("g", 1, hour).lt(f64::INFINITY)),
            invalid_peers(),
        ),
        (
            "peers and contradictory bounds",
            limited(
                Limit::on("x")
                    .gt(2.0)
                    .lt(1.0)
                    .peers(Peers::new("g", 1, hour).gt(1.0)),
            ),
            impossible("x"),
        ),
        (
            "empty kind",
            alone(a().kind("")),
            vec![empty("kind", Some("a"))],
        ),
        (
            "empty value name",
            pair(a(), b()).relate(Relation::same(Field::value(" "), ["a", "b"])),
            vec![empty("same", None)],
        ),
        (
            "only an absent event",
            alone(Pattern::none("a").kind("first")),
            vec![NoEvent, AbsentEntity(name("a"))],
        ),
        (
            "time of an unknown event",
            Rule::new("rule", Outcome::emit("created", "a").at("x")).event(a()),
            vec![UnknownEvent(name("x"))],
        ),
        (
            "time of several events",
            Rule::new("rule", Outcome::emit("created", "a").at("a")).event(
                Pattern::many("a", Count::at_least(2).within(TimeSpan::from_mins(1))).kind("first"),
            ),
            vec![TimeNotSingle(name("a"))],
        ),
        (
            "time of an absent event",
            Rule::new("rule", Outcome::emit("created", "a").at("b"))
                .event(a())
                .event(Pattern::none("b").kind("second"))
                .time(TimeLimit::new("a", "b", TimeSpan::from_mins(1))),
            vec![TimeNotSingle(name("b"))],
        ),
        (
            "name used twice",
            pair(a(), b()).event(b()),
            vec![DuplicateEvent(name("b"))],
        ),
        (
            "unknown event in a time limit",
            pair(a(), b()).time(TimeLimit::new("a", "x", hour)),
            vec![UnknownEvent(name("x"))],
        ),
        (
            "event linked to itself",
            pair(a(), b()).relate(Relation::linked("uses", "a", "a")),
            vec![SameEvent(name("a"))],
        ),
        (
            "relation without events",
            pair(a(), b()).relate(Relation::same(Field::Entity, [""; 0])),
            vec![EmptyRelation],
        ),
        (
            "several events compared with an absent one",
            pair(a(), Pattern::many("b", Count::at_least(2)).kind("second"))
                .event(Pattern::none("c").kind("third"))
                .time(TimeLimit::new("a", "c", hour))
                .relate(Relation::same(Field::Entity, ["b", "c"])),
            vec![NoSingleEvent(name("b"))],
        ),
        (
            "no link allowed",
            pair(a(), b()).relate(Relation::linked_within("uses", "a", "b", 0)),
            vec![ZeroHops(name("uses"))],
        ),
        (
            "event without a time limit",
            pair(a(), b()).event(Pattern::none("c").kind("third")),
            vec![NoTimeLimit(name("c"))],
        ),
        (
            "events connected only through an absent one",
            Rule::new("gap", Outcome::cause("a"))
                .event(a())
                .event(b())
                .event(Pattern::none("c").kind("third"))
                .time(TimeLimit::new("a", "c", hour))
                .time(TimeLimit::new("b", "c", hour)),
            vec![NoTimeLimit(name("b"))],
        ),
        (
            "minimum above maximum",
            pair(a(), b()).time(TimeLimit::new("a", "b", TEN_MINUTES).min(hour)),
            vec![ReversedTime {
                from: name("a"),
                to: name("b"),
            }],
        ),
        (
            "count of zero",
            burst(Count::at_least(0).within(hour)),
            vec![ZeroCount(name("a"))],
        ),
        (
            "count in no time",
            burst(Count::at_least(2).within(TimeSpan::ZERO)),
            vec![EmptySpan(name("a"))],
        ),
        (
            "count without a time",
            burst(Count::at_least(2)),
            vec![NoSpan(name("a"))],
        ),
        (
            "sum without a time",
            burst(Count::at_least(1).sum("x", 5.0)),
            vec![NoSpan(name("a"))],
        ),
        (
            "sum of an empty name",
            burst(Count::at_least(1).sum("", 5.0).within(hour)),
            vec![empty("sum", Some("a"))],
        ),
        (
            "sum of zero",
            burst(Count::at_least(1).sum("x", 0.0).within(hour)),
            invalid_sum(),
        ),
        (
            "sum that is not a number",
            burst(Count::at_least(1).sum("x", f64::INFINITY).within(hour)),
            invalid_sum(),
        ),
        (
            "limit without a bound",
            limited(Limit::on("x")),
            impossible("x"),
        ),
        (
            "limit that is not a number",
            limited(Limit::on("x").gt(f64::NAN)),
            impossible("x"),
        ),
        (
            "limit no number meets",
            limited(Limit::on("x").gt(5.0).lte(5.0)),
            impossible("x"),
        ),
        (
            "limit one number meets",
            limited(Limit::on("x").gte(5.0).lte(5.0)),
            vec![],
        ),
        (
            "several causes",
            pair(Pattern::many("a", Count::at_least(2)).kind("first"), b()),
            vec![CauseNotSingle(name("a"))],
        ),
        (
            "cause of an absence",
            pair(a(), Pattern::none("b").kind("second")),
            vec![NoEffect(name("a"))],
        ),
        (
            "minimum percentage of zero",
            pair(a(), many()).relate_min_percent(Relation::linked("uses", "a", "b"), 0),
            vec![InvalidMinPercent(0)],
        ),
        (
            "minimum percentage above 100",
            pair(a(), many()).relate_min_percent(Relation::linked("uses", "a", "b"), 101),
            vec![InvalidMinPercent(101)],
        ),
        (
            "minimum percentage of a group",
            pair(a(), many())
                .relate_min_percent(Relation::same(Field::group("line"), ["a", "b"]), 100),
            vec![],
        ),
        (
            "minimum percentage of a relation without a total",
            pair(a(), many()).relate_min_percent(Relation::same(Field::Entity, ["a", "b"]), 50),
            vec![MinPercentRelation],
        ),
        (
            "minimum percentage of a failure",
            pair(a(), many()).relate_min_percent(Relation::cut_off("uses", "a", "b"), 50),
            vec![MinPercentRelation],
        ),
        (
            "minimum percentage without a count",
            pair(a(), b()).relate_min_percent(Relation::linked("uses", "a", "b"), 50),
            vec![MinPercentCount],
        ),
        (
            "minimum percentage for an absent event",
            pair(a(), many())
                .event(Pattern::none("c").kind("third"))
                .time(TimeLimit::new("a", "c", TimeSpan::from_mins(5)))
                .relate_min_percent(Relation::linked("uses", "a", "c"), 50),
            vec![MinPercentCount],
        ),
        (
            "preferred value without a cause",
            alone(a()).prefer_largest("x"),
            vec![PreferLargestWithoutCause],
        ),
        (
            "silent event that is not the cause",
            pair(a(), b().or_silent()).relate(Relation::linked("uses", "a", "b")),
            vec![SilentNotCause(name("b"))],
        ),
        (
            "silent event with a limit",
            pair(a().or_silent().limit(Limit::on("x").gt(1.0)), b())
                .relate(Relation::linked("uses", "a", "b")),
            vec![SilentKind(name("a"))],
        ),
        (
            "silent event without a link",
            pair(a().or_silent(), b()).relate(Relation::same(Field::Entity, ["a", "b"])),
            vec![SilentWithoutLink(name("a"))],
        ),
        (
            "silent event with a link to an absent event",
            pair(a().or_silent(), b())
                .event(Pattern::none("c").kind("c"))
                .relate(Relation::linked("uses", "a", "c"))
                .time(TimeLimit::new("a", "c", TimeSpan::from_mins(1))),
            vec![SilentWithoutLink(name("a"))],
        ),
    ];
    for (case, rule, expected) in cases {
        assert_eq!(problems(rule), expected, "{case}");
    }
}

#[test]
fn reports_missing_link_and_group_kinds() {
    let rules = RuleSet::builder()
        .rule(
            pair(a(), b())
                .relate(Relation::linked("usess", "a", "b"))
                .relate(Relation::cut_off("uses", "a", "b"))
                .relate(Relation::same(Field::group("site"), ["a", "b"])),
        )
        .rule(Rule::new("s", Outcome::emit("k", "a")).event(
            a().limit(Limit::on("x").peers(Peers::new("pool", 1, TimeSpan::from_mins(1)).gt(1.0))),
        ))
        .build()
        .unwrap();
    let topology = Topology::builder()
        .link("web", "uses", "db")
        .origin("db")
        .build()
        .unwrap();
    let errors = rules.check_topology(&topology).unwrap_err();
    let found: Vec<&RuleProblem> = errors.as_slice().iter().map(|e| e.problem()).collect();
    assert_eq!(
        found,
        [
            &RuleProblem::UnknownLinkKind("usess".into()),
            &RuleProblem::NoPaths("uses".into()),
            &RuleProblem::UnknownGroupKind("site".into()),
            &RuleProblem::UnknownGroupKind("pool".into()),
        ]
    );
}

#[test]
fn shared_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Event>();
    assert_send_sync::<RuleSet>();
    assert_send_sync::<Functions>();
    assert_send_sync::<Topology>();
}

#[test]
fn rejects_unsuitable_functions() {
    let found = |rule: Rule| -> Vec<RuleProblem> {
        let functions = Functions::new().with("f", |_| true).with(" ", |_| true);
        match RuleSet::builder().functions(functions).rule(rule).build() {
            Ok(_) => Vec::new(),
            Err(errors) => errors
                .into_iter()
                .map(|error| error.problem().clone())
                .collect(),
        }
    };
    let f = |of: &[&str]| Relation::function("f", of.iter().copied());
    let many = |name: &str| Pattern::many(name, Count::at_least(1)).kind("k");
    assert_eq!(found(pair(a(), b()).relate(f(&["b", "a"]))), []);
    assert_eq!(found(pair(a(), many("b")).relate(f(&["a", "b"]))), []);
    assert_eq!(found(pair(a(), many("b")).relate(f(&["b"]))), []);
    let absent = Pattern::none("c").kind("k");
    let three = pair(a(), many("b"))
        .event(absent)
        .time(TimeLimit::new("a", "c", TEN_MINUTES));
    assert_eq!(found(three.clone().relate(f(&["c", "a"]))), []);
    for of in [&["a", "b", "c"][..], &["b", "c"]] {
        assert_eq!(
            found(three.clone().relate(f(of))),
            [RuleProblem::SeveralCounts("f".to_owned())]
        );
    }
    assert_eq!(
        found(pair(a(), b()).relate(f(&[]))),
        [RuleProblem::EmptyRelation]
    );
    assert_eq!(
        found(pair(a(), b()).relate(f(&["a", "a", "z"]))),
        [
            RuleProblem::SameEvent("a".to_owned()),
            RuleProblem::UnknownEvent("z".to_owned())
        ]
    );
    assert_eq!(
        found(pair(a(), b()).relate(Relation::function("g", ["a"]))),
        [RuleProblem::UnknownFunction("g".to_owned())]
    );
    assert_eq!(
        found(pair(a(), b()).relate(Relation::function(" ", ["a"]))),
        [empty("function", None)]
    );
    let silent = pair(a().or_silent(), b()).relate(Relation::linked("on", "a", "b"));
    assert_eq!(found(silent.clone().relate(f(&["b"]))), []);
    assert_eq!(
        found(silent.relate(f(&["b", "a"]))),
        [RuleProblem::SilentInFunction {
            function: "f".to_owned(),
            event: "a".to_owned()
        }]
    );
}

#[test]
fn rejects_unsuitable_differences() {
    let different = |of: &[&str]| Relation::different(Field::Entity, of.iter().copied());
    let many = |name: &str| Pattern::many(name, Count::at_least(1)).kind("k");
    let three = pair(a(), many("b"))
        .event(Pattern::none("c").kind("k"))
        .time(TimeLimit::new("a", "c", TEN_MINUTES));
    for of in [["a", "b"], ["c", "a"]] {
        assert_eq!(problems(three.clone().relate(different(&of))), []);
    }
    for of in [&["a", "b", "c"][..], &["b", "c"]] {
        assert_eq!(
            problems(three.clone().relate(different(of))),
            [RuleProblem::DifferentCounts(Field::Entity)]
        );
    }
    let two = |of: &[&str]| problems(pair(a(), b()).relate(different(of)));
    let name = |name: &str| name.to_owned();
    assert_eq!(two(&[]), [RuleProblem::EmptyRelation]);
    assert_eq!(two(&["a"]), [RuleProblem::DifferentAlone(name("a"))]);
    assert_eq!(two(&["a", "a"]), [RuleProblem::SameEvent(name("a"))]);
    assert_eq!(two(&["a", "z"]), [RuleProblem::UnknownEvent(name("z"))]);
    let unnamed = Relation::different(Field::value(" "), ["a", "b"]);
    assert_eq!(
        problems(pair(a(), b()).relate(unnamed)),
        [empty("different", None)]
    );

    let grouped = Relation::different(Field::group("site"), ["a", "b"]);
    let rules = RuleSet::builder().rule(pair(a(), b()).relate(grouped.clone()));
    let rules = rules.build().unwrap();
    let errors = rules.check_topology(&Topology::default()).unwrap_err();
    assert_eq!(
        *errors.as_slice()[0].problem(),
        RuleProblem::UnknownGroupKind(name("site"))
    );
    let rules = RuleSet::builder().rule(pair(a(), b()).relate(grouped));
    let errors = rules.ignore(Field::group("site"), "x").build().unwrap_err();
    assert_eq!(
        *errors.as_slice()[0].problem(),
        RuleProblem::UnusedIgnore(Field::group("site"))
    );
}

#[test]
fn rejects_unsuitable_weights() {
    let problems = |rule: Rule, weights: &[(&str, Weight)]| {
        let mut rules = RuleSet::builder().rule(rule);
        for (kind, weight) in weights {
            rules = rules.weight(*kind, weight.clone());
        }
        let errors = rules.build().map(|_| ()).unwrap_err();
        let problems = errors
            .as_slice()
            .iter()
            .map(|error| error.problem().clone());
        problems.collect::<Vec<_>>()
    };
    let rule = || Rule::new("r", Outcome::emit("y", "a")).event(Pattern::one("a").kind("k"));
    let invalid = RuleProblem::InvalidWeight("k".to_owned());
    for weight in [
        Weight::fixed(-0.1),
        Weight::fixed(1_000_000.5),
        Weight::fixed(f64::NAN),
        Weight::fixed(f64::INFINITY),
        Weight::value(" "),
    ] {
        assert_eq!(
            problems(rule(), &[("k", weight)]),
            std::slice::from_ref(&invalid)
        );
    }
    for weight in [0.0, 0.5, 1_000_000.0] {
        let rules = RuleSet::builder().rule(rule());
        assert!(rules.weight("k", Weight::fixed(weight)).build().is_ok());
    }
    let one = || Weight::fixed(1.0);
    assert_eq!(
        problems(rule(), &[("k", one()), ("k", one())]),
        [RuleProblem::DuplicateWeight("k".to_owned())]
    );
    for kind in ["y", "K", ""] {
        assert_eq!(
            problems(rule(), &[(kind, one())]),
            [RuleProblem::UnusedWeight(kind.to_owned())]
        );
    }
    let tagged = Rule::new("t", Outcome::emit("y", "a")).event(Pattern::one("a").tag("t"));
    let rules = RuleSet::builder().rule(tagged).weight("any", one());
    assert!(rules.build().is_ok());
}

#[test]
fn a_value_is_a_number_or_a_text() {
    let number = Value::from(Number::new(2.5).unwrap());
    assert_eq!((number.as_number(), number.as_text()), (Some(2.5), None));
    let text = Value::from("2.5");
    assert_eq!((text.as_number(), text.as_text()), (None, Some("2.5")));
}

#[test]
fn an_empty_name_is_reported_with_its_key() {
    let a = || Pattern::one("a").kind("x");
    let hour = TimeSpan::from_mins(60);
    let burst = |count: Count| Pattern::many("a", count.within(hour)).kind("x");
    let rule = |outcome, pattern| Rule::new("r", outcome).event(pattern);
    let emit = || Outcome::emit("y", "a");
    let linked = |relation| {
        let pair = rule(emit(), a()).event(Pattern::one("b").kind("x"));
        pair.relate(relation).time(TimeLimit::new("a", "b", hour))
    };
    for (rule, key, event) in [
        (Rule::new(" ", emit()).event(a()), "id", None),
        (rule(emit(), a().tag("")), "tag", Some("a")),
        (
            rule(emit(), a().limit(Limit::on("").gt(1.0))),
            "value",
            Some("a"),
        ),
        (
            rule(emit(), burst(Count::at_least(1).distinct(Field::group("")))),
            "distinct",
            Some("a"),
        ),
        (linked(Relation::linked("", "a", "b")), "linked", None),
        (linked(Relation::cut_off("", "a", "b")), "cut_off", None),
        (
            rule(Outcome::cause("a"), a())
                .event(Pattern::one("b").kind("x"))
                .time(TimeLimit::new("a", "b", hour))
                .prefer_largest(" "),
            "prefer_largest",
            None,
        ),
        (rule(Outcome::emit("", "a"), a()), "emit", None),
        (rule(emit().keep(""), a()), "keep", None),
        (
            rule(Outcome::emit("y", ""), Pattern::one("").kind("x")),
            "as",
            None,
        ),
    ] {
        let errors = RuleSet::builder().rule(rule).build().unwrap_err();
        let problems: Vec<_> = errors.as_slice().iter().map(|one| one.problem()).collect();
        assert_eq!(problems, [&empty(key, event)]);
    }
    let text = empty("kind", Some("a")).to_string();
    assert_eq!(text, "a name in `kind` of event `a` is empty");
}

#[test]
fn a_shared_value_requires_two_entries() {
    let shared = |of: &[&str]| Relation::shared(Field::Tag, of.iter().copied());
    let many = |name: &str| Pattern::many(name, Count::at_least(1)).kind("k");
    let three = pair(a(), many("b"))
        .event(Pattern::none("c").kind("k"))
        .time(TimeLimit::new("a", "c", TEN_MINUTES));
    assert_eq!(problems(three.clone().relate(shared(&["c", "a"]))), []);
    assert_eq!(
        problems(three.relate(shared(&["a", "b", "c"]))),
        [RuleProblem::SharedCounts(Field::Tag)]
    );
    let two = |relation: Relation| problems(pair(a(), b()).relate(relation));
    assert_eq!(two(shared(&[])), [RuleProblem::EmptyRelation]);
    assert_eq!(
        two(shared(&["a"])),
        [RuleProblem::SharedAlone("a".to_owned())]
    );
    assert_eq!(
        two(Relation::shared(Field::value(" "), ["a", "b"])),
        [empty("shared", None)]
    );
    let rules = pair(a(), b()).relate(Relation::shared(Field::group("site"), ["a", "b"]));
    let rules = RuleSet::builder().rule(rules).build().unwrap();
    let errors = rules.check_topology(&Topology::default()).unwrap_err();
    assert_eq!(
        *errors.as_slice()[0].problem(),
        RuleProblem::UnknownGroupKind("site".to_owned())
    );
}

#[test]
fn rejects_unsuitable_comparisons_of_sums() {
    let relation =
        |first: &str, second: &str| EventSum::new("v", first).lt(EventValue::new("w", second));
    let text = |name: &str| name.to_owned();
    let many = || Pattern::many("b", Count::at_least(1)).kind("second");
    assert_eq!(problems(pair(a(), many()).relate(relation("b", "a"))), []);
    let count = Count::at_least(1).sum("v", 3.0);
    let sum = Pattern::many("b", count).kind("second");
    assert_eq!(problems(pair(a(), sum).relate(relation("b", "a"))), []);
    for (event, first, second, expected) in [
        (b(), "b", "a", vec![RuleProblem::SumWithoutCount(text("b"))]),
        (
            Pattern::none("b").kind("second"),
            "b",
            "a",
            vec![
                RuleProblem::SumWithoutCount(text("b")),
                RuleProblem::NoEffect(text("a")),
            ],
        ),
        (
            many(),
            "a",
            "b",
            vec![RuleProblem::SumWithoutCount(text("a"))],
        ),
        (many(), "b", "z", vec![RuleProblem::UnknownEvent(text("z"))]),
        (many(), "z", "a", vec![RuleProblem::UnknownEvent(text("z"))]),
        (many(), "b", "b", vec![RuleProblem::SameEvent(text("b"))]),
    ] {
        let rule = pair(a(), event).relate(relation(first, second));
        assert_eq!(problems(rule), expected, "{first} {second}");
    }
    let span = Count::at_least(1).within(TimeSpan::from_mins(1));
    let within = Pattern::many("b", span).kind("second");
    assert_eq!(
        problems(pair(a(), within).relate(relation("b", "a"))),
        [RuleProblem::SumWithSpan(text("b"))]
    );
    let other = pair(a(), many())
        .event(Pattern::many("c", Count::at_least(2)).kind("third"))
        .time(TimeLimit::new("a", "c", TimeSpan::from_hours(1)));
    assert_eq!(
        problems(other.relate(relation("b", "c"))),
        [RuleProblem::NoSingleEvent(text("b"))]
    );
    let unnamed = EventSum::new("", "b").gte(EventValue::new("", "a"));
    assert_eq!(
        problems(pair(a(), many()).relate(unnamed)),
        [empty("sum", Some("b")), empty("value", Some("a"))]
    );
    let silent = pair(a().or_silent(), many()).relate(Relation::linked("uses", "b", "a"));
    assert_eq!(
        problems(silent.relate(relation("b", "a"))),
        [RuleProblem::SilentInValue(text("a"))]
    );
}

#[test]
fn rejects_a_negative_tolerance() {
    let number = |number: f64| Number::new(number).unwrap();
    for tolerance in [Tolerance::Absolute, Tolerance::Percent] {
        let first = || EventValue::new("v", "a");
        let second = || EventValue::new("w", "b");
        let accepted = first().gt_with_tolerance(second(), tolerance(number(0.0)));
        assert_eq!(problems(pair(a(), b()).relate(accepted)), []);
        let below = tolerance(number(-0.1));
        let rejected = first().lt_with_tolerance(second(), below);
        assert_eq!(
            problems(pair(a(), b()).relate(rejected)),
            [RuleProblem::NegativeTolerance(below)]
        );
        let many = Pattern::many("b", Count::at_least(1)).kind("second");
        let sum = EventSum::new("w", "b").gt_with_tolerance(first(), below);
        assert_eq!(
            problems(pair(a(), many).relate(sum)),
            [RuleProblem::NegativeTolerance(below)]
        );
    }
}

#[test]
fn rejects_unsuitable_comparisons_of_values() {
    let relation =
        |first: &str, second: &str| EventValue::new("v", first).lt(EventValue::new("w", second));
    let text = |name: &str| name.to_owned();
    assert_eq!(problems(pair(a(), b()).relate(relation("b", "a"))), []);
    assert_eq!(
        problems(pair(a(), b()).relate(relation("a", "a"))),
        [RuleProblem::SameEvent(text("a"))]
    );
    assert_eq!(
        problems(pair(a(), b()).relate(relation("a", "z"))),
        [RuleProblem::UnknownEvent(text("z"))]
    );
    let unnamed = EventValue::new("v", "a").gte(EventValue::new("", "b"));
    assert_eq!(
        problems(pair(a(), b()).relate(unnamed)),
        [empty("value", Some("b"))]
    );
    let hour = TimeSpan::from_hours(1);
    let absent = || {
        pair(a(), b())
            .event(Pattern::none("c").kind("third"))
            .time(TimeLimit::new("a", "c", hour))
    };
    assert_eq!(problems(absent().relate(relation("c", "a"))), []);
    let counted = pair(a(), Pattern::many("b", Count::at_least(2)).kind("second"))
        .event(Pattern::none("c").kind("third"))
        .time(TimeLimit::new("a", "c", hour));
    assert_eq!(
        problems(counted.relate(relation("c", "b"))),
        [RuleProblem::NoSingleEvent(text("b"))]
    );
    let silent = pair(a().or_silent(), b()).relate(Relation::linked("uses", "b", "a"));
    assert_eq!(
        problems(silent.relate(relation("b", "a"))),
        [RuleProblem::SilentInValue(text("a"))]
    );
}
