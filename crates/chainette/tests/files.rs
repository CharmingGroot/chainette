#![cfg(feature = "yaml")]

use std::fs;
use std::path::Path;

use chainette::{
    Count, Errors, Field, FileError, FileProblem, Functions, Limit, Outcome, Pattern, Peers,
    Relation, Rule, RuleFile, RuleProblem, RuleSet, TimeLimit, TimeSpan, Topology, TopologyError,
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
            let functions = Functions::new().with("exceeds", |_| true);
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
    assert_eq!(rules, 24);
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
    let known = "expected one of `id`, `version`, `provisional`, `events`, `relate`, `time`, `cause`, `emit`";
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
                 in `first_match`"
                    .to_owned(),
                "line 4: rule `d`: a rule in `first_match` requires `emit` instead of `cause`"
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
