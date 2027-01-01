#![cfg(feature = "yaml")]

use std::fs;
use std::path::Path;

use chainette::{
    Correlator, Count, Errors, Event, EventValue, Field, FileError, FileProblem, Functions, Limit,
    Number, Outcome, Pattern, Peers, Relation, Rule, RuleFile, RuleProblem, RuleSet, Setting,
    Settings, TimeLimit, TimeSpan, Timestamp, Topology, TopologyError,
};

fn text(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(root.join(path)).unwrap()
}

fn lines(errors: &Errors<FileError>) -> Vec<Option<u64>> {
    errors.as_slice().iter().map(FileError::line).collect()
}

/// A valid rule in which `from` is replaced by `to`.
fn changed(from: &str, to: &str) -> Errors<FileError> {
    let valid = "
rules:
  - id: r
    events:
      - { as: a, kind: first }
      - { as: b, kind: second, count: { gte: 2 }, span: 5m }
    relate: [{ linked: uses, from: a, to: b }]
    time: [{ from: a, to: b, max: 10m }]
    cause: a
";
    assert!(RuleSet::from_yaml(valid).is_ok());
    assert!(valid.contains(from), "{from}");
    RuleSet::from_yaml(&valid.replacen(from, to, 1)).unwrap_err()
}

#[test]
fn every_key_reaches_the_rule() {
    let read = RuleSet::from_yaml(
        "
context: [batch_start]
rules:
  - id: chain
    version: 4
    events:
      - { as: a, kind: down, silent: allowed }
      - { as: b, kinds: [slow, failed], tag: user, count: { gte: 3, distinct: { group: site } }, span: 5m }
      - { as: c, tags: [planned, manual], count: 0 }
      - { as: d, kind: load, value: { cpu: { gte: 80, lt: 95.5 }, disk: { gt: 1, lte: 2 } } }
      - { as: e, kind: load, value: { cpu: { gt: 1, peers: { group: pool, ratio: { gt: 1.5, lte: 9 }, count: { gte: 3 }, within: 1m } } } }
    relate:
      - { linked: uses, from: b, to: a, hops: 3 }
      - { linked: uses, from: d, to: a }
      - { cut_off: connected, from: a, to: d }
      - { same: entity, of: [a, c] }
      - { same: order_id, of: [a, d] }
      - { different: { group: site }, of: [d, a] }
      - { shared: tag, of: [a, d] }
      - { same: { value: entity }, of: [a, d] }
    time:
      - { from: a, to: b, min: -1m, max: 2h }
      - { from: a, to: c, max: 1d }
      - { from: a, to: d, max: 30s }
      - { from: a, to: e, max: 30s }
    cause: a
  - id: note
    events: [{ as: x, kind: login, count: { gte: 2, distinct: ip }, sum: { bytes: { gte: 0.5 } }, span: 500ms }]
    emit: { kind: spread, entity: x, keep: [account, ip] }
",
    )
    .unwrap();

    let chain = Rule::new("chain", Outcome::cause("a"))
        .with_version(4)
        .event(Pattern::one("a").kind("down").or_silent())
        .event(
            Pattern::many(
                "b",
                Count::at_least(3)
                    .distinct(Field::group("site"))
                    .within(TimeSpan::from_mins(5)),
            )
            .kind("slow")
            .kind("failed")
            .tag("user"),
        )
        .event(Pattern::none("c").tag("planned").tag("manual"))
        .event(
            Pattern::one("d")
                .kind("load")
                .limit(Limit::on("cpu").gte(80.0).lt(95.5))
                .limit(Limit::on("disk").gt(1.0).lte(2.0)),
        )
        .event(
            Pattern::one("e").kind("load").limit(
                Limit::on("cpu").gt(1.0).peers(
                    Peers::new("pool", 3, TimeSpan::from_mins(1))
                        .gt(1.5)
                        .lte(9.0),
                ),
            ),
        )
        .relate(Relation::linked_within("uses", "b", "a", 3))
        .relate(Relation::linked("uses", "d", "a"))
        .relate(Relation::cut_off("connected", "a", "d"))
        .relate(Relation::same(Field::Entity, ["a", "c"]))
        .relate(Relation::same(Field::value("order_id"), ["a", "d"]))
        .relate(Relation::different(Field::group("site"), ["d", "a"]))
        .relate(Relation::shared(Field::Tag, ["a", "d"]))
        .relate(Relation::same(Field::value("entity"), ["a", "d"]))
        .time(TimeLimit::new("a", "b", TimeSpan::from_hours(2)).min(TimeSpan::from_mins(-1)))
        .time(TimeLimit::new("a", "c", TimeSpan::from_days(1)))
        .time(TimeLimit::new("a", "d", TimeSpan::from_secs(30)))
        .time(TimeLimit::new("a", "e", TimeSpan::from_secs(30)));
    let note = Rule::new(
        "note",
        Outcome::emit("spread", "x").keep("account").keep("ip"),
    )
    .event(
        Pattern::many(
            "x",
            Count::at_least(2)
                .distinct(Field::value("ip"))
                .sum("bytes", 0.5)
                .within(TimeSpan::from_millis(500)),
        )
        .kind("login"),
    );
    assert_eq!(read.rules(), [chain, note]);
    assert!(read.is_context("batch_start"));
}

#[test]
fn a_topology_file_gives_the_same_topology_as_the_builder() {
    let topology = Topology::from_yaml(
        "
undirected: [connected]
origins: [noc]
links:
  - [core, connected, noc]
  - [web, uses, core]
groups:
  site: { north: [core, web], south: [web] }
",
    )
    .unwrap();
    assert_eq!(topology.linked("noc", "connected", 1), ["core"]);
    assert_eq!(topology.linked("core", "uses", 1), [""; 0]);
    assert_eq!(topology.cut_off_by("core", "connected"), ["core"]);
    assert_eq!(
        topology.groups_of("web", "site").collect::<Vec<_>>(),
        ["north", "south"]
    );
}

#[test]
fn a_complete_set_of_network_rules_fits_the_format() {
    let rules = RuleSet::from_yaml(&text("tests/files/network-rules.yaml")).unwrap();
    let topology = Topology::from_yaml(&text("tests/files/network-topology.yaml")).unwrap();
    assert_eq!(rules.rules().len(), 15);
    assert_eq!(rules.check_topology(&topology), Ok(()));
    assert_eq!(
        topology.cut_off_by("core-1/p1", "connected"),
        ["acc-1", "acc-1/p1", "core-1/p1"]
    );
}

#[test]
fn every_example_in_the_reference_is_accepted() {
    let reference = text("../../docs/RULES.md");
    let examples: Vec<&str> = reference
        .split("```yaml\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .collect();
    let topology = examples
        .iter()
        .find(|example| example.contains("links:"))
        .map(|example| Topology::from_yaml(example).unwrap())
        .unwrap();
    let mut rules = 0;
    let mut settings = Vec::new();
    for example in examples {
        if example.contains("rules:") {
            let functions = Functions::new().with("exceeds_order", |_| true);
            let read = RuleSet::from_yaml_with(example, functions)
                .unwrap_or_else(|e| panic!("{e}\n{example}"));
            assert_eq!(read.check_topology(&topology), Ok(()), "{example}");
            rules += read.rules().len();
        } else if example.starts_with("meta:") {
            settings.push(example);
        }
    }
    let rule = rule("one", "x", "y");
    let (_, files) =
        RuleSet::from_yaml_files([("a", settings[0]), ("b", &rule)], Functions::new()).unwrap();
    assert_eq!(files[0].name(), Some("Disk load"));
    assert_eq!(rules, 43);
    let examples = |start: &str| {
        let mut examples = reference.split("```yaml\n").skip(1);
        let example = examples.find(|example| example.starts_with(start)).unwrap();
        example.split("```").next().unwrap()
    };
    let settings = Settings::from_yaml(examples("job_limit:")).unwrap();
    let rules = with_settings(examples("settings:"), &settings).unwrap();
    assert_eq!(rules.settings()["job_limit"].to_string(), "7m");
}

#[test]
fn rejects_unknown_and_missing_keys() {
    for (from, to, names) in [
        ("cause: a", "couse: a", "couse"),
        ("kind: first", "kind: first, knd: x", "knd"),
        ("gte: 2", "gte: 2, lte: 5", "lte"),
        ("max: 10m", "max: 10m, within: 5m", "within"),
        ("- id: r\n    ", "- ", "id"),
        ("as: a, ", "", "as"),
    ] {
        let errors = changed(from, to);
        assert!(
            matches!(errors.as_slice()[0].problem(), FileProblem::Yaml(message) if message.contains(names)),
            "{to}: {errors}"
        );
    }
}

#[test]
fn explains_values_of_the_wrong_form() {
    for (from, to, message) in [
        ("max: 10m", "max: 10", "unit"),
        ("max: 10m", "max: 10min", "unit"),
        ("span: 5m", "span: 1h30m", "unit"),
        ("count: { gte: 2 }", "count: 2", "{ gte: 2 }"),
        ("count: { gte: 2 }", "count: -1", "negative"),
        ("count: { gte: 2 }", "sum: { x: { gt: 2 } }", "gte"),
        ("gte: 2", "gte: 2, distinct: group", "{ group: site }"),
        ("kind: first", "kind: first, silent: yes please", "allowed"),
    ] {
        let errors = changed(from, to).to_string();
        assert!(errors.contains(message), "{to}: {errors}");
    }
}

#[test]
fn rejects_keys_that_contradict_each_other() {
    let rule = || "r".to_owned();
    let both = |first, second| FileProblem::BothKeys {
        rule: rule(),
        keys: [first, second],
    };
    for (from, to, expected) in [
        (
            "kind: first",
            "kind: first, kinds: [x]",
            both("kind", "kinds"),
        ),
        ("kind: first", "tag: x, tags: [y]", both("tag", "tags")),
        (
            "cause: a",
            "cause: a\n    emit: { kind: x, entity: a }",
            both("cause", "emit"),
        ),
        (
            "kind: first",
            "kind: first, value: { x: { gt: 1, gte: 1 } }",
            both("gt", "gte"),
        ),
        (
            "kind: first",
            "kind: first, value: { x: { lt: 1, lte: 1 } }",
            both("lt", "lte"),
        ),
        (
            "kind: first",
            "kind: first, value: { x: { peers: { group: g, ratio: { gt: 1, gte: 1 }, count: { gte: 1 }, within: 1m } } }",
            both("gt", "gte"),
        ),
        ("    cause: a\n", "", FileProblem::NoOutcome(rule())),
        (
            "kind: first",
            "kind: first, span: 5m",
            FileProblem::SpanWithoutCount {
                rule: rule(),
                event: "a".into(),
            },
        ),
        (
            "kind: first",
            "kind: first, count: 0, sum: { x: { gte: 1 } }",
            both("count: 0", "sum"),
        ),
        ("linked: uses, ", "", FileProblem::RelationForm(rule())),
        (
            "linked: uses, ",
            "linked: uses, tolerance: 1, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "linked: uses, tolerance_percent: 1, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "function: f, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "function: f, of: [a, b], ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "linked: uses, same: entity, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "different: entity, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "same: entity, shared: tag, of: [a, b]",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "same: entity, different: kind, of: [a, b]",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "cut_off: uses, hops: 2, ",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "value: x, of: a",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "value: x, of: [a], gt: { value: x, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "value: x, of: a, gt: { value: x, of: b }, lt: { value: y, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "sum: x, of: a",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "sum: x, of: [a], gt: { value: x, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "sum: x, value: x, of: a, gt: { value: x, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "same: x, of: a",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "same: x, of: [a, b], gt: { value: x, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, from: a, to: b",
            "same: x, value: x, of: a, gt: { value: x, of: b }",
            FileProblem::RelationForm(rule()),
        ),
        (
            "linked: uses, ",
            "linked: uses, gt: { value: x, of: b }, ",
            FileProblem::RelationForm(rule()),
        ),
    ] {
        let errors = changed(from, to);
        assert_eq!(errors.as_slice().len(), 1, "{errors}");
        assert_eq!(*errors.as_slice()[0].problem(), expected);
    }
}

#[test]
fn every_error_has_the_line_of_its_rule() {
    let errors = RuleSet::from_yaml(
        "rules:
  - id: same
    events: [{ as: a, kind: x }]
    emit: { kind: y, entity: a }

  - id: no-result
    events: [{ as: a, kind: x }]

  - id: same
    events: [{ as: a, kind: x }]
    emit: { kind: z, entity: b }
",
    )
    .unwrap_err();
    assert_eq!(lines(&errors), [Some(6), Some(9), Some(9)], "{errors}");
    assert!(matches!(
        errors.as_slice()[2].problem(),
        FileProblem::Rule(error) if *error.problem() == RuleProblem::DuplicateId
    ));

    let errors = Topology::from_yaml(
        "undirected: [connected]
origins:
  - noc
links:
  - [a, uses, b]
  - [a, uses, a]
",
    )
    .unwrap_err();
    assert_eq!(lines(&errors), [Some(6), Some(1), Some(3)]);
    assert!(matches!(
        errors.as_slice()[0].problem(),
        FileProblem::Topology(TopologyError::SelfLink { .. })
    ));

    let errors = RuleSet::from_yaml("rules:\n  - id: r\n    evnts: []\n").unwrap_err();
    assert_eq!(lines(&errors), [Some(3)], "{errors}");
}

#[test]
fn messages_describe_the_expected_value() {
    let whole = "expected a whole number from 0 to 4294967295, found";
    for (from, to, expected) in [
        ("gte: 2", "gte: -1", format!("{whole} `-1`")),
        ("gte: 2", "gte: 1.5", format!("{whole} `1.5`")),
        ("gte: 2", "gte: 4294967296", format!("{whole} `4294967296`")),
        ("gte: 2", "gte: ", format!("{whole} no value")),
        (
            "max: 10m }",
            "max: 10m }, 5m",
            "expected keys with values".into(),
        ),
        ("id: r", "id: [r]", "expected a text".into()),
        ("id: r", "id: ", "expected a text, found no value".into()),
        (
            "cause: a",
            "cuase: a",
            "unknown key `cuase`, expected one of".into(),
        ),
        ("- id: r\n    ", "- ", "missing key `id`".into()),
    ] {
        let errors = changed(from, to);
        let [error] = errors.as_slice() else {
            panic!("{to}: {errors}");
        };
        let error = error.problem().to_string();
        assert!(error.starts_with(&expected), "{to}: {error}");
        assert!(
            expected.ends_with("one of") || error == expected,
            "{to}: {error}"
        );
    }
    let limit = "rules:\n  - id: r\n    events:\n      - { as: äöü, kind: k, value: { ms: { gt: \"5\" } } }";
    let expected = "line 4: expected a number without quotes, found `\"5\"`";
    assert_eq!(RuleSet::from_yaml(limit).unwrap_err().to_string(), expected);
    for (text, expected) in [
        ("links: x", "line 1: expected a list"),
        ("- a", "line 1: expected keys with values"),
        (
            "links:\n  - [web, uses, db]\n  - [web, uses, \"\"]",
            "line 3: a name in the link from `web` to `` of kind `uses` is empty",
        ),
        (
            "groups: { site: { \"\": [web] } }",
            "a name in the group `` of kind `site` with the entity `web` is empty",
        ),
    ] {
        assert_eq!(Topology::from_yaml(text).unwrap_err().to_string(), expected);
    }
}

#[test]
fn messages_use_the_keys_of_the_file() {
    for (text, expected) in [
        (
            "origins: [a]\norigins: [b]\n",
            "line 2: the key `origins` is given twice",
        ),
        (
            "links:\n  - [a, uses]\n",
            "line 2: invalid length 2, expected a link in the form [from, kind, to]",
        ),
        (
            "link: []\n",
            "line 1: unknown key `link`, expected one of `links`, `undirected`, \
             `dependent`, `origins`, `groups`",
        ),
        (
            "links: [[a, uses, b]]\ndependent:\n  uses: form\n",
            "line 3: unknown value `form`, expected `from` or `to`",
        ),
        (
            "links: [[a, uses, b]]\nundirected: [uses]\ndependent:\n  uses: from\n",
            "line 4: the kind `uses` is both undirected and dependent",
        ),
        (
            "links: [[a, uses, b]]\ndependent:\n  use: from\n",
            "line 3: the kind `use` is not used by any link",
        ),
    ] {
        assert_eq!(Topology::from_yaml(text).unwrap_err().to_string(), expected);
    }
    for link in ["[a, uses, b, c]", "a uses b", "[a, [uses], b]"] {
        let errors = Topology::from_yaml(&format!("links:\n  - {link}\n")).unwrap_err();
        assert_eq!(lines(&errors), [Some(2)], "{errors}");
    }
}

#[test]
fn several_texts_form_one_topology() {
    let services = "undirected: [wire]
dependent: { uses: from }
links: [[web, uses, db], [db, wire, switch]]
groups: { site: { north: [web] } }
";
    let network = "dependent: { uses: from }
origins: [core]
links: [[switch, wire, core], [web, uses, db]]
groups: { site: { north: [db], south: [core] }, line: { a: [db] } }
";
    let one = "undirected: [wire]
dependent: { uses: from }
origins: [core]
links: [[web, uses, db], [db, wire, switch], [switch, wire, core]]
groups: { site: { north: [web, db], south: [core] }, line: { a: [db] } }
";
    let one = format!("{:?}", Topology::from_yaml(one).unwrap());
    let texts = [("services", services), ("network", network)];
    assert_eq!(
        format!("{:?}", Topology::from_yaml_files(texts).unwrap()),
        one
    );
    let reversed = Topology::from_yaml_files(texts.into_iter().rev()).unwrap();
    assert_eq!(format!("{reversed:?}"), one);
}

#[test]
fn errors_in_several_topology_texts_contain_the_path() {
    let error = |texts: [&str; 2]| {
        let [a, b] = texts;
        let read = Topology::from_yaml_files([("a", a), ("b", b)]);
        read.unwrap_err().to_string()
    };
    let links = "links:\n  - [web, uses, db]\n";
    for (second, expected) in [
        (
            "links:\n  - [a, uses, b]\n  - [a, uses, a]\n",
            "b:3: `a` has a `uses` link to itself",
        ),
        (
            "links:\n  - [a, uses, \"\"]\n",
            "b:2: a name in the link from `a` to `` of kind `uses` is empty",
        ),
        (
            "groups:\n  site: { north: [\"\"] }\n",
            "b: a name in the group `north` of kind `site` with the entity `` is empty",
        ),
        (
            "undirected: [use]\n",
            "b:1: the kind `use` is not used by any link",
        ),
        (
            "\ndependent: { use: to }\n",
            "b:2: the kind `use` is not used by any link",
        ),
        ("\n\norigins: [app]\n", "b:3: the origin `app` has no link"),
        ("links: [[web, uses, db]\n", "b:"),
    ] {
        let found = error([links, second]);
        let is_expected = match expected {
            "b:" => found.starts_with(expected),
            _ => found == expected,
        };
        assert!(is_expected, "{found}");
    }

    let from = format!("{links}dependent: {{ uses: from }}\n");
    assert_eq!(
        error([&from, "\ndependent:\n  uses: to\n"]),
        "b:3: the kind `uses` has a different dependent entity at a:3"
    );
    assert_eq!(
        error([&from, "undirected: [uses]\n"]),
        "a:3: the kind `uses` is both undirected and dependent"
    );
    assert_eq!(
        error(["link: []\n", "origin: []\n"])
            .lines()
            .map(|line| &line[..4])
            .collect::<Vec<_>>(),
        ["a:1:", "b:1:"]
    );
}

#[test]
fn a_topology_with_100000_links_is_accepted() {
    let links: Vec<String> = (0..100_000)
        .map(|i| format!("  - [n{i}, uses, n{}]\n", i + 1))
        .collect();
    let topology = Topology::from_yaml(&format!("links:\n{}", links.concat())).unwrap();
    assert_eq!(topology.links().count(), 100_000);
    assert_eq!(topology.linked("n99998", "uses", 5), ["n100000", "n99999"]);
}

#[test]
fn the_dependent_entity_is_one_end_of_a_link() {
    let topology = Topology::from_yaml(
        "links: [[web, uses, db], [pump, supplies, press]]
dependent: { uses: from, supplies: to }
",
    )
    .unwrap();
    assert_eq!(topology.impact_of("db").unwrap().dependent(), ["web"]);
    assert_eq!(topology.impact_of("pump").unwrap().dependent(), ["press"]);
    assert!(topology.impact_of("web").unwrap().is_empty());
}

#[test]
fn an_incomplete_file_is_an_error() {
    for text in ["", "rules:\n  - id: [\n", "context: [a]\n"] {
        assert!(RuleSet::from_yaml(text).is_err(), "{text}");
    }
}

#[test]
fn errors_are_in_the_order_of_the_file() {
    let errors = RuleSet::from_yaml(
        "rules:
  - id: one
    events: [{ as: a, kind: y }]
    emit: { kind: x, entity: a }
  - id: two
    events: [{ as: a, kind: x }]
    emit: { kind: y, entity: a }
  - id: no-result
    events: [{ as: a, kind: x }]
",
    )
    .unwrap_err();
    assert_eq!(lines(&errors), [Some(2), Some(8)], "{errors}");
}

#[test]
fn reports_invalid_ignore_entries() {
    let rules = "
rules:
  - id: repeated
    events: [{ as: f, kind: fail, count: { gte: 2 }, span: 10m }]
    relate: [{ same: account, of: [f] }, { same: entity, of: [f] }]
    emit: { kind: repeated, entity: f }
";
    for (entry, message) in [
        (
            "{ same: acount, values: [robot] }",
            "line 2: `ignore` refers to the value `acount`, which no `same` or `shared` relation uses",
        ),
        (
            "{ same: account }",
            "line 2: `ignore` for the value `account` has neither `values` nor `above`",
        ),
        (
            "{ same: entity, values: [7] }",
            "line 2: `ignore` contains a number for the entity, which requires a text in quotes",
        ),
    ] {
        let text = format!("ignore:\n  - {entry}\n{rules}");
        let errors = RuleSet::from_yaml(&text).unwrap_err();
        assert_eq!(errors.to_string(), message);
    }
    let text = format!("ignore:\n  - {{ same: account, values: [true] }}\n{rules}");
    let message = RuleSet::from_yaml(&text).unwrap_err().to_string();
    assert!(message.contains("a text or a number"), "{message}");
}

#[test]
fn a_rule_file_refers_to_functions_by_name() {
    let text = "
rules:
  - id: r
    events: [{ as: a, kind: x }, { as: b, kind: y }]
    relate: [{ function: fits, of: [b, a] }]
    time: [{ from: a, to: b, max: 1m }]
    emit: { kind: z, entity: a }
";
    let functions = Functions::new().with("fits", |_| true);
    let read = RuleSet::from_yaml_with(text, functions.clone()).unwrap();
    let rule = Rule::new("r", Outcome::emit("z", "a"))
        .event(Pattern::one("a").kind("x"))
        .event(Pattern::one("b").kind("y"))
        .relate(Relation::function("fits", ["b", "a"]))
        .time(TimeLimit::new("a", "b", TimeSpan::from_mins(1)));
    assert_eq!(read.rules(), [rule]);

    let errors = RuleSet::from_yaml(text).unwrap_err();
    let expected = "line 3: rule `r`: no function is registered with the name `fits`";
    assert_eq!(errors.to_string(), expected);
    let errors = RuleSet::from_yaml_with(&text.replace("fits", "Fits"), functions).unwrap_err();
    assert_eq!(errors.as_slice().len(), 1);
}

/// Reads texts with paths and returns the errors.
fn errors_of(texts: &[(&str, &str)]) -> String {
    let read = RuleSet::from_yaml_files(texts.iter().copied(), Functions::new());
    read.unwrap_err().to_string()
}

#[test]
fn a_tolerance_requires_a_limit_without_equality() {
    let read = |relation: &str| {
        let text = format!(
            "
settings: {{ rounding: 1.5, span: 5m, below: -1 }}
rules:
  - id: r
    events: [{{ as: a, kind: x }}, {{ as: b, kind: y, count: {{ gte: 1 }} }}]
    relate: [{{ {relation} }}]
    time: [{{ from: a, to: b, max: 1h }}]
    emit: {{ kind: f, entity: a }}
"
        );
        let errors = RuleSet::from_yaml(&text).err();
        let errors = errors.map(|errors| errors.to_string());
        let errors = errors
            .as_deref()
            .and_then(|text| text.split_once("rule `r`: "));
        errors.map_or_else(String::new, |(_, text)| text.to_owned())
    };
    for first in ["value: v, of: a", "sum: v, of: b"] {
        let other = if first.ends_with('a') { "b" } else { "a" };
        let read = |key: &str, tolerance: &str| {
            read(&format!(
                "{first}, {key}: {{ value: w, of: {other} }}, {tolerance}"
            ))
        };
        for tolerance in [
            "tolerance: 0",
            "tolerance: $rounding",
            "tolerance_percent: 250.5",
        ] {
            assert_eq!(read("gt", tolerance), "");
            assert_eq!(read("lt", tolerance), "");
            for key in ["gte", "lte"] {
                let expected = format!("a tolerance requires `gt` or `lt`, found `{key}`");
                assert_eq!(read(key, tolerance), expected);
            }
        }
        let expected = "`tolerance_percent` is -0.5, but must not be negative";
        assert_eq!(read("gt", "tolerance_percent: -0.5"), expected);
        let expected = "`tolerance` is -1, but must not be negative";
        assert_eq!(read("lt", "tolerance: $below"), expected);
        for tolerance in ["tolerance: 1, tolerance_percent: 1", "tolerance: $span"] {
            assert_ne!(read("gt", tolerance), "", "{tolerance}");
        }
    }
    let infinite = "value: v, of: a, gt: { value: w, of: b }, tolerance: 1e999";
    let rule = format!(
        "rules: [{{ id: r, events: [{{ as: a, kind: x }}, {{ as: b, kind: y }}], relate: [{{ {infinite} }}], time: [{{ from: a, to: b, max: 1h }}], cause: a }}]"
    );
    assert!(RuleSet::from_yaml(&rule).is_err());
}

/// Returns the first cell of each line of the table in a section of the index.
fn forms<'a>(index: &'a str, section: &str) -> Vec<&'a str> {
    let (_, rest) = index.split_once(&format!("\n## {section}\n")).unwrap();
    let lines = rest.split("\n## ").next().unwrap().lines();
    let forms = lines.filter_map(|line| line.strip_prefix("| `")?.split("` |").next());
    forms.filter(|form| !form.contains("...")).collect()
}

/// A form is valid for an entry with or without `count`, and for a rule with `cause` or `emit`.
#[test]
fn every_form_in_the_index_is_accepted() {
    let index = text("../../docs/INDEX.md");
    let is_accepted = |rules: &str| {
        let functions = Functions::new().with("exceeds_order", |_| true);
        RuleSet::from_yaml_with(rules, functions).is_ok()
    };
    let (one, many) = ("kind: disk_full", "kind: disk_full, count: { gte: 1 }");
    let (relate, time) = (
        "{ linked: uses, from: a, to: b }",
        "{ from: a, to: b, max: 1h }",
    );
    let results = [
        "cause: a",
        "emit: { kind: late, entity: b }",
        "emit: { kind: late, entity: a }",
    ];
    let rule = |a: &str, b: &str, relate: &str, time: &str, result: &str| {
        format!(
            "rules: [{{ id: r, events: [{{ as: a, {a} }}, {{ as: b, {b} }}], \
             relate: [{relate}], time: [{time}], {result} }}]"
        )
    };
    let mut checked = 0;
    let mut check = |section: &str, rules: &dyn Fn(&str) -> Vec<String>| {
        for form in forms(&index, section) {
            assert!(
                rules(form).iter().any(|rules| is_accepted(rules)),
                "{section}: {form}"
            );
            checked += 1;
        }
    };
    check("Entries", &|form| {
        let is_selected = form.starts_with("kind") || form.starts_with("tag");
        let entry = if is_selected {
            form.to_owned()
        } else {
            format!("{one}, {form}")
        };
        let rules = results.iter().map(|result| {
            let other = if result.starts_with("cause") {
                many
            } else {
                one
            };
            rule(&entry, other, relate, time, result)
        });
        rules.collect()
    });
    check("Relations", &|form| {
        let entries = [(one, one), (many, one), (one, many)];
        let rules = entries.iter().flat_map(|(a, b)| {
            let rules = results.iter();
            rules.map(|result| rule(a, b, form, time, result))
        });
        rules.collect()
    });
    check("Time limits", &|form| {
        vec![rule(one, one, relate, form, results[0])]
    });
    check("Results", &|form| vec![rule(one, one, relate, time, form)]);
    check("Rules", &|form| {
        let result = format!("{form}, {}", results[1]);
        let rule = rule(one, one, relate, time, &result);
        vec![match form.starts_with("id:") {
            true => rule.replace("id: r, ", ""),
            false => rule,
        }]
    });
    check("Rule files", &|form| {
        let other = "kind: line_stopped";
        let limits = [time, "{ from: a, to: b, max: $limit }"];
        let rules = limits.iter().map(|time| {
            let customer = "{ same: customer, of: [a, b] }";
            let rules = rule(one, other, customer, time, results[0]);
            format!("{form}\n{rules}")
        });
        rules.collect()
    });
    for form in forms(&index, "Topology files") {
        let links = "links: [[web, uses, db], [web, connected, core]]";
        let topologies = [form.to_owned(), format!("{form}\n{links}")];
        let mut topologies = topologies.iter();
        assert!(
            topologies.any(|text| Topology::from_yaml(text).is_ok()),
            "{form}"
        );
        checked += 1;
    }
    assert_eq!(checked, 51);
}

fn rule(id: &str, from: &str, to: &str) -> String {
    format!(
        "rules:\n  - id: {id}\n    events: [{{ as: a, kind: {from} }}]\n    emit: {{ kind: {to}, entity: a }}\n"
    )
}

#[test]
fn several_texts_form_one_rule_set() {
    let settings = "
meta: { type: rules, name: Shared, description: For all rules, owner: platform }
context: [start]
ignore: [{ same: account, values: [robot] }]
";
    let first = "
context: [stop]
ignore: [{ same: account, above: 9 }]
rules:
  - id: repeated
    events: [{ as: f, kind: failure, count: { gte: 2 }, span: 10m }]
    relate: [{ same: account, of: [f] }]
    emit: { kind: repeated, entity: f }
";
    let second = rule("before", "x", "failure");
    let texts = [("s", settings), ("a", first), ("b", &second)];
    let (rules, files) = RuleSet::from_yaml_files(texts, Functions::new()).unwrap();
    let ids: Vec<&str> = rules.rules().iter().map(Rule::id).collect();
    assert_eq!(ids, ["before", "repeated"]);
    assert!(rules.is_context("start") && rules.is_context("stop"));

    let (reversed, _) =
        RuleSet::from_yaml_files(texts.into_iter().rev(), Functions::new()).unwrap();
    assert_eq!(format!("{rules:?}"), format!("{reversed:?}"));

    let [shared, first, _] = files.as_slice() else {
        panic!("{files:?}")
    };
    assert_eq!((shared.path(), shared.rules().len()), ("s", 0));
    let meta = (shared.name(), shared.description(), shared.owner());
    assert_eq!(
        meta,
        (Some("Shared"), Some("For all rules"), Some("platform"))
    );
    assert_eq!(
        (first.name(), first.rules()),
        (None, &["repeated".to_owned()][..])
    );
    let paths: Vec<&str> = files.iter().map(RuleFile::path).collect();
    assert_eq!(paths, ["s", "a", "b"]);
}

#[test]
fn errors_across_texts_refer_to_the_affected_paths() {
    let (one, two) = (rule("one", "x", "y"), rule("two", "y", "x"));
    assert_eq!(
        errors_of(&[("a.yaml", &one), ("b.yaml", &two)]),
        "a.yaml:2: circular dependency between rules: \
         `one` in a.yaml uses `two` in b.yaml uses `one`"
    );
    assert_eq!(
        errors_of(&[("a.yaml", &one), ("b.yaml", &one), ("c.yaml", &one)]),
        "b.yaml:2: rule `one`: another rule has the same id at a.yaml:2\n\
         c.yaml:2: rule `one`: another rule has the same id at a.yaml:2"
    );
    let unused = "ignore: [{ same: account, values: [robot] }]";
    let message =
        "`ignore` refers to the value `account`, which no `same` or `shared` relation uses";
    assert_eq!(
        errors_of(&[("a.yaml", unused), ("b.yaml", &one), ("c.yaml", unused)]),
        format!("a.yaml:1: {message}\nc.yaml:1: {message}")
    );
    let text = "ignore: [{ same: entity, values: [robot] }]";
    let number = "ignore: [{ same: entity, values: [7] }]";
    let same = "rules:
  - id: repeated
    events: [{ as: f, kind: x, count: { gte: 2 }, span: 10m }]
    relate: [{ same: entity, of: [f] }]
    emit: { kind: repeated, entity: f }
";
    assert_eq!(
        errors_of(&[("a.yaml", text), ("b.yaml", number), ("c.yaml", same)]),
        "b.yaml:1: `ignore` contains a number for the entity, which requires a text in quotes"
    );
    let errors = errors_of(&[("a.yaml", "links: []"), ("b.yaml", &one), ("c.yaml", "[")]);
    let lines: Vec<&str> = errors.lines().collect();
    assert!(
        lines[0].starts_with("a.yaml:1: unknown key `links`"),
        "{errors}"
    );
    assert!(lines[1].starts_with("c.yaml:1: "), "{errors}");
}

#[test]
fn at_least_one_rule_is_required() {
    for text in ["rules: []", "context: [start]"] {
        let errors = RuleSet::from_yaml(text).unwrap_err();
        assert_eq!(*errors.as_slice()[0].problem(), FileProblem::NoRules);
        assert_eq!(errors_of(&[("a", text)]), "a: no rule is defined");
        assert_eq!(errors_of(&[("a", text), ("b", text)]), "no rule is defined");
    }
    assert_eq!(errors_of(&[]), "no rule is defined");
}

#[test]
fn metadata_accepts_only_known_keys_and_types() {
    let valid = rule("one", "x", "y");
    for (meta, message) in [
        (
            "{ type: topology }",
            "unknown value `topology`, expected `rules`",
        ),
        ("{ nmae: Typo }", "unknown key `nmae`"),
    ] {
        let errors = RuleSet::from_yaml(&format!("meta: {meta}\n{valid}")).unwrap_err();
        assert_eq!(lines(&errors), [Some(1)], "{errors}");
        assert!(errors.to_string().contains(message), "{errors}");
    }
}

#[test]
fn a_group_is_an_item_of_the_rules() {
    let text = "
rules:
  - { id: z, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }
  - first_match:
      - { id: y, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }
      - { id: x, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }
  - { id: w, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }
";
    let (rules, files) = RuleSet::from_yaml_files([("a", text)], Functions::new()).unwrap();
    assert_eq!(files[0].rules(), ["z", "y", "x", "w"]);
    let ids: Vec<&str> = rules.rules().iter().map(Rule::id).collect();
    assert_eq!(ids, ["w", "y", "x", "z"]);
}

#[test]
fn weights_are_read_from_several_files() {
    let rules = "
rules:
  - id: r
    events: [{ as: a, kind: x }, { as: b, kinds: [y, z], count: { gte: 1 } }]
    time: [{ from: a, to: b, max: 1m }]
    cause: a
";
    let read = |weights: &str| {
        let texts = [("a.yaml", rules), ("b.yaml", weights)];
        let read = RuleSet::from_yaml_files(texts, Functions::new());
        read.map(|(rules, _)| rules).map_err(|errors| {
            let errors = errors.as_slice().iter();
            errors.map(ToString::to_string).collect::<Vec<_>>()
        })
    };
    let form = "an entry of `weights` requires `kind` or `kinds`, and `value` or `weight`";
    for (weights, expected) in [
        ("weights: [{ kind: x }]", format!("b.yaml:1: {form}")),
        ("weights: [{ weight: 1 }]", format!("b.yaml:1: {form}")),
        ("weights: [{ kinds: [], weight: 1 }]", format!("b.yaml:1: {form}")),
        ("weights: [{ kind: x, kinds: [y], weight: 1 }]", format!("b.yaml:1: {form}")),
        ("weights: [{ kind: x, value: v, weight: 1 }]", format!("b.yaml:1: {form}")),
        (
            "weights:\n  - { kinds: [x, y], weight: 1 }\n  - { kind: y, value: v }",
            "b.yaml:3: `weights` contains the kind `y` more than once".to_owned(),
        ),
        (
            "weights:\n  - { kind: x, weight: 1 }\n  - { kind: w, weight: 1 }",
            "b.yaml:3: `weights` contains the kind `w`, which no rule selects".to_owned(),
        ),
        (
            "weights: [{ kind: x, weight: -1 }]",
            "b.yaml:1: the weight of `x` requires a number from 0 to 1000000 or the name of a value"
                .to_owned(),
        ),
        (
            "weights: [{ kind: x, weight: $large }]",
            "b.yaml:1: the setting `large` is not defined".to_owned(),
        ),
        (
            "settings: { large: 5m }\nweights: [{ kind: x, weight: $large }]",
            "b.yaml:2: the setting `large` is 5m, expected a number".to_owned(),
        ),
        (
            "weights: [{ kind: x, importance: 1 }]",
            "b.yaml:1: unknown key `importance`, expected one of `kind`, `kinds`, `value`, `weight`"
                .to_owned(),
        ),
    ] {
        assert_eq!(read(weights).unwrap_err(), [expected], "{weights}");
    }

    let weights = "settings: { large: 2.5 }\nweights: [{ kinds: [y, z], weight: $large }]";
    let correlator = Correlator::new(read(weights).unwrap(), Topology::default()).unwrap();
    let at = Timestamp::from_millis(0);
    let event = |kind: &str| Event::new(kind, kind, "s", at);
    let report = correlator.run(["x", "y", "z"].map(event), at).unwrap();
    assert_eq!(report.incidents()[0].weight(), Number::new(6.0));
}

#[test]
fn errors_in_a_group_have_a_line_and_a_reason() {
    let rule = |id: &str| {
        format!("{{ id: {id}, events: [{{ as: j, kind: k }}], emit: {{ kind: o, entity: j }} }}")
    };
    let messages = |items: &str| {
        let errors = RuleSet::from_yaml(&format!("rules:\n{items}")).unwrap_err();
        let messages = errors.as_slice().iter().map(ToString::to_string);
        messages.collect::<Vec<_>>()
    };
    let (a, b) = (rule("a"), rule("b"));
    let known = "expected one of `id`, `version`, `provisional`, `enabled`, `valid`, `events`, `relate`, `time`, `cause`, `prefer_largest`, `emit`";
    for (items, expected) in [
        (
            format!("  - first_match:\n    - {a}\n    - {a}\n"),
            vec!["line 4: rule `a`: another rule has the same id".to_owned()],
        ),
        (
            format!("  - first_match:\n    - {a}\n    id: g\n"),
            vec!["line 4: unknown key `id`, expected `first_match`".to_owned()],
        ),
        (
            format!("  - first_match:\n    - first_match: [{a}]\n"),
            vec![format!("line 3: unknown key `first_match`, {known}")],
        ),
        (
            format!("  - unique_match:\n    - {a}\n    first_match: []\n"),
            vec!["line 4: unknown key `first_match`, expected `unique_match`".to_owned()],
        ),
        (
            format!("  - unique_match:\n    - {a}\n    - {}\n", b.replace("emit: { kind: o, entity: j }", "cause: j")),
            vec![
                "line 4: rule `b`: the rule contains no event besides the cause `j`".to_owned(),
                "line 4: rule `b`: a rule in `first_match` or `unique_match` requires `emit` instead of \
                 `cause`"
                    .to_owned(),
            ],
        ),
        (
            format!(
                "  - unique_match:\n    - {a}\n    - {}\n",
                "{ id: a, events: [{ as: j, kind: k, count: { gte: 2 }, span: 5m }], emit: { kind: o, entity: j } }"
            ),
            vec![
                "line 4: rule `a`: event `j` has a count and cannot provide the entity of a rule \
                 in `first_match` or `unique_match`"
                    .to_owned(),
                "line 4: rule `a`: another rule has the same id".to_owned(),
            ],
        ),
        (
            "  - first_match:\n".to_owned(),
            vec!["line 2: expected a list".to_owned()],
        ),
        (
            format!(
                "  - first_match:\n    - {}\n    - {}\n    - {b}\n",
                "{ id: c, events: [{ as: j, kind: k, count: { gte: 2 }, span: 5m }], emit: { kind: o, entity: j } }",
                "{ id: d, events: [{ as: j, kind: k }, { as: x, kind: l }], time: [{ from: j, to: x, max: 1m }], cause: j }",
            ),
            vec![
                "line 3: rule `c`: event `j` has a count and cannot provide the entity of a rule \
                 in `first_match` or `unique_match`"
                    .to_owned(),
                "line 4: rule `d`: a rule in `first_match` or `unique_match` requires `emit` instead of \
                 `cause`"
                    .to_owned(),
            ],
        ),
        (
            format!(
                "  - first_match:\n    - {}\n    - {b}\n",
                "{ id: a, events: [{ as: j, kind: k }, { as: x, kind: o }], time: [{ from: j, to: x, max: 1m }], emit: { kind: p, entity: j } }",
            ),
            vec![
                "line 3: rule `a`: circular dependency between rules: `a` uses `b` uses `a`"
                    .to_owned(),
            ],
        ),
    ] {
        assert_eq!(messages(&items), expected, "{items}");
    }
}

#[test]
fn exceptions_can_be_in_a_separate_file() {
    let rule = "rules: [{ id: a, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }]";
    let exceptions = "
exceptions:
  - { rules: [a], entities: [test-1], reason: test machine }
  - valid: { from: 2026-01-10T01:00:00Z, until: 2026-01-10T03:00:00+01:00 }
    reason: maintenance
";
    let texts = [("rule.yaml", rule), ("exceptions.yaml", exceptions)];
    let (_, files) = RuleSet::from_yaml_files(texts, Functions::new()).unwrap();
    let counts: Vec<usize> = files.iter().map(RuleFile::exceptions).collect();
    assert_eq!(counts, [0, 2]);
}

#[test]
fn errors_in_exceptions_have_a_line_and_a_reason() {
    let rule = "rules: [{ id: a, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }]";
    let time = "a time with an offset, such as 2026-01-05T10:00:00Z";
    for (exception, expected) in [
        (
            "{ rules: [b, a, c], entities: [x], reason: r }",
            "an exception refers to the rule `b`, which does not exist\nline 3: an exception \
             refers to the rule `c`, which does not exist",
        ),
        (
            "{ rules: [a], reason: known }",
            "the exception `known` has neither an entity, a value nor a period",
        ),
        (
            "{ entities: [x], reason: ' ' }",
            "the reason of an exception is empty",
        ),
        ("{ entities: [x] }", "missing key `reason`"),
        (
            "{ rules: [], entities: [x], reason: r }",
            "`rules` of an exception contains no value",
        ),
        (
            "{ values: { user: [] }, entities: [x], reason: r }",
            "`values` of an exception contains no value",
        ),
        (
            "{ valid: {}, entities: [x], reason: r }",
            "`valid` of an exception contains no value",
        ),
        ("{ rules: , entities: [x], reason: r }", "expected a list"),
        (
            "{ valid: { from: 2026-01-10T01:00:00Z, until: 2026-01-10T01:00:00Z }, reason: r }",
            "the period of the exception `r` ends at or before its start",
        ),
        ("{ valid: { from: 2026-01-10 }, reason: r }", time),
        ("{ valid: { until: }, reason: r }", "found no value"),
        ("{ entity: x, reason: r }", "unknown key `entity`"),
    ] {
        let text = format!("{rule}\nexceptions:\n  - {exception}\n");
        let errors = RuleSet::from_yaml(&text).unwrap_err().to_string();
        assert!(errors.starts_with("line 3: "), "{exception}: {errors}");
        assert!(errors.contains(expected), "{exception}: {errors}");
    }
}

#[test]
fn errors_in_provisional_have_a_line_and_a_reason() {
    let rule = |key: &str, outcome: &str| {
        format!(
            "rules:\n  - {{ id: a, {key}, events: [{{ as: j, kind: k }}, {{ as: x, kind: l }}], \
             time: [{{ from: j, to: x, max: 1m }}], {outcome} }}\n"
        )
    };
    let (cause, emit) = ("cause: j", "emit: { kind: o, entity: j }");
    for (text, expected) in [
        (
            rule("provisional: true", cause),
            "line 2: rule `a`: `provisional` requires `emit` instead of `cause`",
        ),
        (rule("provisional: 1", emit), "line 2: "),
        (rule("provisional: ", emit), "line 2: "),
    ] {
        let errors = RuleSet::from_yaml(&text).unwrap_err().to_string();
        assert!(errors.starts_with(expected), "{text}: {errors}");
        assert!(!errors.contains('\n'), "{errors}");
    }
    for text in [
        rule("provisional: false", cause),
        rule("provisional: true", emit),
    ] {
        assert!(RuleSet::from_yaml(&text).is_ok(), "{text}");
    }
}

/// Rules with a setting for each limit.
const LIMITS: &str = "
ignore: [{ same: account, above: 7 }]
rules:
  - id: r
    events:
      - { as: a, kind: k, value: { ms: { gt: 1.5, lt: 90 } } }
      - as: b
        kind: k
        value:
          ms: { gte: 2.5, lte: 80, peers: { group: g, ratio: { gt: 1.25, lte: 12 }, count: { gte: 4 }, within: 2m } }
      - { as: c, kind: k, count: { gte: 3 }, sum: { n: { gte: 1000.5 } }, span: 15m }
    relate:
      - { linked: uses, from: a, to: b, hops: 5 }
      - { same: account, of: [a, b, c] }
    time:
      - { from: a, to: b, min: -30s, max: 10m }
      - { from: b, to: c, max: 11m }
    emit: { kind: z, entity: a }
  - id: s
    events:
      - { as: a, kind: k, value: { ms: { peers: { group: g, ratio: { gte: 1.75, lt: 11 }, count: { gte: 6 }, within: 3m } } } }
    emit: { kind: y, entity: a }
";

fn with_settings(text: &str, settings: &Settings) -> Result<RuleSet, Errors<FileError>> {
    let texts = [("rules.yaml", text)];
    RuleSet::from_yaml_files_with(texts, Functions::new(), settings).map(|(rules, _)| rules)
}

/// The content of a rule set without its settings.
fn content(rules: &RuleSet) -> String {
    let settings = format!("settings: {:?}", rules.settings());
    let text = format!("{rules:?}");
    assert!(text.contains(&settings));
    text.replace(&settings, "")
}

#[test]
fn a_setting_is_identical_to_its_value() {
    let expected = content(&RuleSet::from_yaml(LIMITS).unwrap());
    let limits = [
        "7", "1.5", "90", "2.5", "80", "1.25", "12", "4", "2m", "3", "1000.5", "15m", "5", "-30s",
        "10m", "11m", "1.75", "11", "6", "3m",
    ];
    let mut all = LIMITS.to_owned();
    let mut defaults = String::new();
    let mut others = String::new();
    for (i, value) in limits.into_iter().enumerate() {
        let is_limit = |end: char| {
            let limit = format!(": {value}{end}");
            LIMITS.contains(&limit).then_some(limit)
        };
        let limit = [' ', ','].into_iter().find_map(is_limit).unwrap();
        let reference = |text: &str| {
            let name = limit.replacen(value, &format!("$limit-{i}"), 1);
            text.replacen(&limit, &name, 1)
        };
        let one = format!("settings: {{ limit-{i}: {value} }}{}", reference(LIMITS));
        let read = RuleSet::from_yaml(&one).unwrap_or_else(|errors| panic!("{value}: {errors}"));
        assert_eq!(content(&read), expected, "{value}");
        all = reference(&all);
        let other = if value.ends_with(char::is_alphabetic) {
            "77d"
        } else {
            "77"
        };
        defaults += &format!("  limit-{i}: {other}\n");
        others += &format!("limit-{i}: {value}\n");
    }
    assert_eq!(all.matches('$').count(), limits.len());
    let settings = Settings::from_yaml(&others).unwrap();
    let read = with_settings(&format!("settings:\n{defaults}{all}"), &settings).unwrap();
    assert_eq!(content(&read), expected);
}

const JOBS: &str = "
settings:
  limit: 5m
  retries: 3
rules:
  - id: long-job
    events:
      - { as: start, kind: started }
      - { as: end, kind: finished, count: 0 }
    relate: [{ same: job, of: [start, end] }]
    time: [{ from: start, to: end, max: $limit }]
    emit: { kind: long_job, entity: start }
  - id: retried
    events: [{ as: r, kind: retry, count: { gte: $retries }, span: $limit }]
    relate: [{ same: job, of: [r] }]
    emit: { kind: retried, entity: r }
";

#[test]
fn settings_have_a_default_value() {
    let texts = [("jobs.yaml", JOBS), ("other.yaml", "context: [x]")];
    let settings = Settings::from_yaml("retries: 4").unwrap();
    let (rules, files) = RuleSet::from_yaml_files_with(texts, Functions::new(), &settings).unwrap();
    let values = |settings: &std::collections::BTreeMap<String, Setting>| {
        let values = settings.iter();
        values
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(values(rules.settings()), ["limit: 5m", "retries: 4"]);
    let correlator = Correlator::new(rules.clone(), Topology::default()).unwrap();
    let report = correlator.run(Vec::new(), Timestamp::default()).unwrap();
    assert_eq!(report.settings(), rules.settings());
    assert_eq!(values(files[0].settings()), ["limit: 5m", "retries: 3"]);
    assert!(files[1].settings().is_empty());
    for empty in ["", "# no value\n", "{}"] {
        let settings = Settings::from_yaml(empty).unwrap();
        let rules = with_settings(JOBS, &settings).unwrap();
        assert_eq!(values(rules.settings()), ["limit: 5m", "retries: 3"]);
    }
}

#[test]
fn settings_apply_to_all_files() {
    let (settings, rules) = JOBS.split_at(JOBS.find("rules:").unwrap());
    let one = content(&RuleSet::from_yaml(JOBS).unwrap());
    for texts in [
        [("a", settings), ("b", rules)],
        [("b", rules), ("a", settings)],
    ] {
        let (read, _) = RuleSet::from_yaml_files(texts, Functions::new()).unwrap();
        assert_eq!(content(&read), one);
    }
}

#[test]
fn values_are_formatted_as_in_a_rule_file() {
    let number = |number| Setting::from(chainette::Number::new(number).unwrap());
    for (value, expected) in [
        (TimeSpan::ZERO.into(), "0s"),
        (TimeSpan::from_millis(1_500).into(), "1500ms"),
        (TimeSpan::from_secs(3_599).into(), "3599s"),
        (TimeSpan::from_secs(-60).into(), "-1m"),
        (TimeSpan::from_mins(90).into(), "90m"),
        (TimeSpan::from_hours(1).into(), "1h"),
        (TimeSpan::from_hours(48).into(), "2d"),
        (number(3.0), "3"),
        (number(-0.5), "-0.5"),
    ] {
        assert_eq!(value.to_string(), expected);
        let read = format!("settings: {{ x: {expected} }}\nrules: []");
        let errors = RuleSet::from_yaml(&read).unwrap_err().to_string();
        assert!(!errors.contains("expected"), "{errors}");
    }
}

#[test]
fn an_invalid_setting_is_an_error() {
    let limit = "a number, or an integer with the unit ms, s, m, h or d, such as 15m";
    let changed = |from: &str, to: &str| {
        assert!(JOBS.contains(from), "{from}");
        let errors = with_settings(&JOBS.replacen(from, to, 1), &Settings::new()).unwrap_err();
        errors.as_slice().iter().map(ToString::to_string).collect()
    };
    let cases: [(&str, &str, Vec<String>); 15] = [
        (
            "max: $limit",
            "max: $limits",
            vec!["6: rule `long-job`: the setting `limits` is not defined".into()],
        ),
        (
            "gte: $retries }, span: $limit",
            "gte: $x }, span: $x",
            vec![
                "4: the setting `retries` is not used".into(),
                "13: rule `retried`: the setting `x` is not defined".into(),
            ],
        ),
        (
            "span: $limit",
            "span: $retries",
            vec![
                "13: rule `retried`: the setting `retries` is 3, expected a time such as 15m"
                    .into(),
            ],
        ),
        (
            "gte: $retries",
            "gte: $limit",
            vec![
                "4: the setting `retries` is not used".into(),
                "13: rule `retried`: the setting `limit` is 5m, expected a whole number from 0 to \
                 4294967295"
                    .into(),
            ],
        ),
        (
            "retries: 3",
            "retries: -1",
            vec![
                "13: rule `retried`: the setting `retries` is -1, expected a whole number from 0 \
                 to 4294967295"
                    .into(),
            ],
        ),
        (
            "retries: 3",
            "retries: 4294967296",
            vec![
                "13: rule `retried`: the setting `retries` is 4294967296, expected a whole number from 0 \
                 to 4294967295"
                    .into(),
            ],
        ),
        (
            "retries: 3",
            "retries: 2.5",
            vec![
                "13: rule `retried`: the setting `retries` is 2.5, expected a whole number from 0 \
                 to 4294967295"
                    .into(),
            ],
        ),
        (
            "retries: 3",
            "retries: 3\n  unused: 1",
            vec!["5: the setting `unused` is not used".into()],
        ),
        (
            "limit: 5m",
            "limit: 5 minutes",
            vec![format!("3: expected {limit}, found `5 minutes`")],
        ),
        (
            "limit: 5m",
            "limit:",
            vec![format!("3: expected {limit}, found no value")],
        ),
        (
            "limit: 5m",
            "limit: [5m]",
            vec![format!("3: expected {limit}, found a list")],
        ),
        (
            "limit: 5m",
            "limit: $retries",
            vec![format!("3: expected {limit}, found `$retries`")],
        ),
        (
            "limit: 5m",
            "limit: .inf",
            vec!["3: expected a number without quotes, found `.inf`".into()],
        ),
        (
            "limit: 5m",
            "limit: 5m\n  limit: 7m",
            vec!["4: the key `limit` is given twice".into()],
        ),
        (
            "limit: 5m",
            "limit: 5m\n  a b: 1",
            vec![
                "4: the name of the setting `a b` can only contain letters, digits, `_` and `-`"
                    .into(),
                "4: the setting `a b` is not used".into(),
            ],
        ),
    ];
    for (from, to, expected) in cases {
        let found: Vec<String> = changed(from, to);
        let expected: Vec<String> = expected
            .iter()
            .map(|error| format!("rules.yaml:{error}"))
            .collect();
        assert_eq!(found, expected, "{to}");
    }
}

#[test]
fn an_error_of_a_rule_does_not_hide_its_settings() {
    for (from, to) in [
        ("    emit: { kind: long_job, entity: start }\n", ""),
        ("count: 0 }", "count: 0, kinds: [x] }"),
        ("of: [start, end] }]", "of: [start, end], hops: $retries }]"),
        ("count: 0 }", "count: 0, span: $limit }"),
        (
            "kind: finished, count: 0 }",
            "kind: finished, count: 0, value: { n: { gt: $retries, gte: $retries } } }",
        ),
    ] {
        assert!(JOBS.contains(from), "{from}");
        let text = JOBS.replacen("gte: $retries }, span: $limit", "gte: 3 }, span: 5m", 1);
        let text = if to.contains("$retries") {
            text
        } else {
            text.replacen("  retries: 3\n", "", 1)
        };
        let errors = RuleSet::from_yaml(&text.replacen(from, to, 1)).unwrap_err();
        assert_eq!(errors.as_slice().len(), 1, "{to}: {errors}");
    }
}

#[test]
fn a_setting_of_an_ignore_entry_is_verified() {
    let text = JOBS.replacen(
        "rules:",
        "ignore: [{ same: job, above: $limit }]\nrules:",
        1,
    );
    let errors = RuleSet::from_yaml(&text).unwrap_err().to_string();
    let expected =
        "line 5: the setting `limit` is 5m, expected a whole number from 0 to 4294967295";
    assert_eq!(errors, expected);
}

#[test]
fn two_files_cannot_define_the_same_setting() {
    let texts = [("a.yaml", JOBS), ("b.yaml", "\nsettings: { limit: 5m }")];
    let errors = RuleSet::from_yaml_files(texts, Functions::new()).unwrap_err();
    let expected = "b.yaml:2: the setting `limit` is already defined at a.yaml:3";
    assert_eq!(errors.to_string(), expected);
}

#[test]
fn errors_in_given_values_refer_to_their_file() {
    let settings = "# north\nlimit: 7\nlimits: 7m\nretries: 0\n";
    let settings = Settings::from_yaml(settings).unwrap();
    let errors = with_settings(JOBS, &settings.clone().with_path("north.yaml")).unwrap_err();
    let found: Vec<String> = errors.as_slice().iter().map(ToString::to_string).collect();
    let [rule, type_error, unknown] = found.as_slice() else {
        panic!("{errors}");
    };
    assert!(rule.starts_with("rules.yaml:13: rule `retried`"), "{rule}");
    assert_eq!(
        type_error,
        "north.yaml:2: the setting `limit` is 7, expected a time such as the default value 5m"
    );
    assert_eq!(
        unknown,
        "north.yaml:3: the rule files do not define the setting `limits`"
    );
    let errors = with_settings(JOBS, &settings).unwrap_err();
    assert_eq!(lines(&errors), [Some(13), Some(2), Some(3)]);

    let settings = Settings::new().with("retries", TimeSpan::from_mins(1));
    let errors = with_settings(JOBS, &settings).unwrap_err();
    let expected = "the setting `retries` is 1m, expected a number such as the default value 3";
    assert_eq!(errors.to_string(), expected);

    let errors = Settings::from_yaml("limit: 7m\nlimit: 8m\n").unwrap_err();
    assert_eq!(errors.to_string(), "line 2: the key `limit` is given twice");
}

#[test]
fn a_text_with_a_dollar_sign_remains_a_text() {
    let text = "
rules:
  - id: r
    events: [{ as: a, kind: $x, tag: $y }]
    emit: { kind: $z, entity: a }
";
    let rules = RuleSet::from_yaml(text).unwrap();
    let expected =
        Rule::new("r", Outcome::emit("$z", "a")).event(Pattern::one("a").kind("$x").tag("$y"));
    assert_eq!(rules.rules(), [expected]);
}

#[test]
fn notations_of_numbers_and_their_errors_are_unchanged() {
    let rule = |limit: &str| {
        format!(
            "
rules:
  - id: r
    events:
      - as: a
        kind: k
        value:
          ms:
            gt: {limit}
    emit: {{ kind: z, entity: a }}
"
        )
    };
    for (notation, value) in [
        ("+5", 5.0),
        ("-5", -5.0),
        ("5.", 5.0),
        (".5", 0.5),
        ("1e3", 1000.0),
        ("0x10", 16.0),
        ("0o17", 15.0),
        ("010", 10.0),
        ("1_000", 1000.0),
        ("18446744073709551616", 18_446_744_073_709_551_616.0),
        ("300000000000000000000000000000000000000", 3e38),
        ("400000000000000000000000000000000000000", 4e38),
    ] {
        let rules = RuleSet::from_yaml(&rule(notation)).unwrap();
        let expected = Pattern::one("a").kind("k").limit(Limit::on("ms").gt(value));
        let expected = Rule::new("r", Outcome::emit("z", "a")).event(expected);
        assert_eq!(rules.rules(), [expected], "{notation}");
    }
    for notation in ["\"5\"", "5m", "true", "1e400", ".nan", "1,5", "12:30"] {
        let errors = RuleSet::from_yaml(&rule(notation)).unwrap_err().to_string();
        let found = notation.split([',', ':']).next().unwrap();
        let expected = format!("line 9: expected a number without quotes, found `{found}`");
        assert_eq!(errors, expected, "{notation}");
    }
}

#[test]
fn errors_in_enabled_and_valid_have_a_line_and_a_reason() {
    let rule = |keys: &str| {
        format!(
            "rules:\n  - {{ id: a, {keys}, events: [{{ as: j, kind: k }}], emit: {{ kind: o, entity: j }} }}\n"
        )
    };
    let reversed = "line 2: rule `a`: the period in `valid` ends at or before its start";
    for (keys, expected) in [
        ("enabled: 1", "line 2: "),
        ("enabled: ", "line 2: "),
        ("valid: ", "line 2: "),
        ("valid: { from: 2026-01-10 }", "line 2: "),
        (
            "valid: { to: 2026-01-10T01:00:00Z }",
            "line 2: unknown key `to`",
        ),
        (
            "valid: {}",
            "line 2: rule `a`: `valid` has neither `from` nor `until`",
        ),
        (
            "valid: { from: 2026-01-10T01:00:00Z, until: 2026-01-10T01:00:00Z }",
            reversed,
        ),
        (
            "enabled: false, valid: { from: 2026-01-10T02:00:00Z, until: 2026-01-10T01:00:00Z }",
            reversed,
        ),
    ] {
        let errors = RuleSet::from_yaml(&rule(keys)).unwrap_err().to_string();
        assert!(errors.starts_with(expected), "{keys}: {errors}");
        assert!(!errors.contains('\n'), "{errors}");
    }
}

#[test]
fn a_disabled_rule_is_validated() {
    let rule = |id: &str, kind: &str, emit: &str| {
        format!(
            "  - {{ id: {id}, enabled: false, events: [{{ as: j, kind: {kind} }}], \
             emit: {{ kind: {emit}, entity: j }} }}\n"
        )
    };
    let cycle = format!("rules:\n{}{}", rule("a", "k", "l"), rule("b", "l", "k"));
    let errors = RuleSet::from_yaml(&cycle).unwrap_err().to_string();
    assert!(errors.contains("circular dependency"), "{errors}");
    let twice = format!("rules:\n{}{}", rule("a", "k", "l"), rule("a", "k", "l"));
    let errors = RuleSet::from_yaml(&twice).unwrap_err().to_string();
    assert!(errors.starts_with("line 3: "), "{errors}");

    let unused = "
settings: { limit: 5m }
exceptions: [{ rules: [b], entities: [x], reason: r }]
rules:
  - { id: b, enabled: false, events: [{ as: j, kind: k, count: { gte: 2 }, span: $limit }], emit: { kind: o, entity: j } }
  - { id: a, enabled: false, events: [{ as: j, kind: k }], emit: { kind: o, entity: j } }
";
    let (rules, files) = RuleSet::from_yaml_files([("r.yaml", unused)], Functions::new()).unwrap();
    assert!(rules.rules().is_empty());
    let ids: Vec<&str> = rules.disabled().iter().map(|rule| rule.id()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(files[0].disabled(), ["b", "a"]);
    assert_eq!(files[0].rules(), ["b", "a"]);
}

#[test]
fn errors_in_once_have_a_line_and_a_reason() {
    let rule = |entry: &str, other: &str, outcome: &str| {
        format!(
            "rules:\n  - {{ id: a, events: [{{ as: j, kind: k }}, {{ as: x, kind: l, {entry} }}{other}], \
             relate: [{{ linked: on, from: j, to: x }}], \
             time: [{{ from: j, to: x, max: 1m }}{}], {outcome} }}\n",
            if other.is_empty() {
                ""
            } else {
                ", { from: j, to: y, max: 1m }"
            }
        )
    };
    let emit = "emit: { kind: o, entity: j }";
    for (text, expected) in [
        (
            rule("count: { gte: 1 }, once: true", "", emit),
            "line 2: rule `a`: event `x` has a count and cannot contain `once`",
        ),
        (
            rule("count: 0, once: true", "", emit),
            "line 2: rule `a`: event `x` has a count and cannot contain `once`",
        ),
        (
            rule(
                "silent: allowed",
                ", { as: y, kind: m, once: true }",
                "cause: x",
            ),
            "line 2: rule `a`: event `y` contains `once`, which a rule with a silent event does \
             not support",
        ),
        (rule("once: 1", "", emit), "line 2: "),
        (rule("once: ", "", emit), "line 2: "),
    ] {
        let errors = RuleSet::from_yaml(&text).unwrap_err().to_string();
        assert!(errors.starts_with(expected), "{text}: {errors}");
        assert!(!errors.contains('\n'), "{errors}");
    }
    let counted = rule("count: { gte: 1 }, once: false", "", emit);
    assert!(RuleSet::from_yaml(&counted).is_ok());
}

#[test]
fn errors_in_max_listed_events_have_a_line_and_a_reason() {
    let rule = |entry: &str, outcome: &str| {
        format!(
            "settings: {{ listed: 3 }}\nrules:\n  - {{ id: b, events: [{{ as: m, kind: k, \
             count: {{ gte: $listed }}, span: 1m }}], emit: {{ kind: p, entity: m }} }}\n  \
             - {{ id: a, events: [{{ as: j, kind: k }}, \
             {{ as: x, kind: l, {entry} }}], relate: [{{ linked: on, from: j, to: x }}], \
             time: [{{ from: j, to: x, max: 1m }}], {outcome} }}\n"
        )
    };
    let emit = "emit: { kind: o, entity: j }";
    for (text, expected) in [
        (
            rule("count: { gte: 1 }, max_listed_events: 0", emit),
            "line 4: rule `a`: `max_listed_events` of event `x` is zero",
        ),
        (
            rule("max_listed_events: 3", emit),
            "line 4: rule `a`: `max_listed_events` of event `x` requires `count` or `sum`",
        ),
        (
            rule("count: 0, max_listed_events: 3", emit),
            "line 4: rule `a`: `max_listed_events` of event `x` requires `count` or `sum`",
        ),
        (
            rule("count: { gte: 1 }, max_listed_events: 3", "cause: j"),
            "line 4: rule `a`: `max_listed_events` of event `x` requires `emit`",
        ),
        (
            rule("count: { gte: 1 }, max_listed_events: -1", emit),
            "line 4: ",
        ),
    ] {
        let errors = RuleSet::from_yaml(&text).unwrap_err().to_string();
        assert!(errors.starts_with(expected), "{text}: {errors}");
        assert!(!errors.contains('\n'), "{errors}");
    }
    let limited = |value: &str| {
        let entry = format!("sum: {{ v: {{ gte: 1 }} }}, max_listed_events: {value}");
        RuleSet::from_yaml(&rule(&entry, emit)).unwrap()
    };
    assert_eq!(limited("$listed").rules(), limited("3").rules());
}

#[test]
fn each_operator_of_a_file_creates_its_relation() {
    let values = || (EventValue::new("x", "a"), EventValue::new("y", "b"));
    let relation = |operator: fn(EventValue, EventValue) -> Relation| {
        let (first, second) = values();
        operator(first, second)
    };
    for (key, expected) in [
        ("gt", relation(EventValue::gt)),
        ("gte", relation(EventValue::gte)),
        ("lt", relation(EventValue::lt)),
        ("lte", relation(EventValue::lte)),
    ] {
        let rules = |relate: &str| {
            format!(
                "
rules:
  - id: r
    events: [{{ as: a, kind: p }}, {{ as: b, kind: q }}]
    relate: [{relate}]
    time: [{{ from: a, to: b, max: 1m }}]
    cause: a
"
            )
        };
        let relate = format!("{{ value: x, of: a, {key}: {{ value: y, of: b }} }}");
        let read = RuleSet::from_yaml(&rules(&relate)).unwrap();
        let rule = Rule::new("r", Outcome::cause("a"))
            .event(Pattern::one("a").kind("p"))
            .event(Pattern::one("b").kind("q"))
            .relate(expected)
            .time(TimeLimit::new("a", "b", TimeSpan::from_mins(1)));
        assert_eq!(read.rules(), [rule]);
        let constant = RuleSet::from_yaml(&rules(&format!("{{ value: x, of: a, {key}: 5 }}")));
        assert!(constant.is_err());
    }
}
