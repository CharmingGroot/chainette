use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use chainette::{Correlator, Event, Functions, RuleSet, TimeSpan, Timestamp, Topology};
use serde_json::Value;

fn run_with_input(arguments: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_chainette"))
        .args(arguments)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn run(arguments: &[&str]) -> Output {
    run_with_input(arguments, "")
}

/// Returns the exit status, the standard output and the standard error.
fn result(output: &Output) -> (i32, String, String) {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    let code = output.status.code().unwrap();
    (code, text(&output.stdout), text(&output.stderr))
}

/// Writes a file for the test `name` and returns its path.
fn file(name: &str, text: &str) -> String {
    let path: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_owned()
}

fn rules_of(example: &str) -> String {
    let name = if example == "factory" {
        "rules"
    } else {
        "rules.yaml"
    };
    format!("{example}/{name}")
}

/// Creates an empty directory for the test `name` and returns its path.
fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn options(example: &str) -> Vec<String> {
    let mut options = vec!["--rules".to_owned(), rules_of(example)];
    if !["jobs", "orders"].contains(&example) {
        options.push(format!("--topology={example}/topology.yaml"));
    }
    options
}

fn with_options<'a>(command: &'a str, options: &'a [String], files: &[&'a str]) -> Vec<&'a str> {
    let mut arguments = vec![command];
    arguments.extend(options.iter().map(String::as_str));
    arguments.extend(files);
    arguments
}

#[test]
fn examples_give_their_expected_results() {
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let entries = fs::read_dir(examples)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    let mut names: Vec<String> = entries
        .filter(|path| path.is_dir())
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["factory", "jobs", "network", "orders", "servers"]);
    for name in names {
        let options = options(&name);
        let (events, expected) = (
            format!("{name}/events.jsonl"),
            format!("{name}/expected.yaml"),
        );
        let output = run(&with_options("test", &options, &[&events, &expected]));
        let passed = format!("{expected}: passed\n");
        assert_eq!(result(&output), (0, passed, String::new()));

        let output = run(&with_options("check", &options, &[]));
        let (code, text, _) = result(&output);
        assert!(code == 0 && text.starts_with(&rules_of(&name)), "{text}");

        let text = fs::read_to_string(Path::new(examples).join(&expected)).unwrap();
        for key in ["incidents:", "created:", "unexplained:"] {
            assert!(text.contains(key), "{expected}: {key}");
        }

        let output = run(&with_options("run", &options, &[&events]));
        let (_, text, _) = result(&output);
        assert!(!text.contains("warning:"), "{text}");
    }
}

#[test]
fn the_json_output_contains_the_report_of_the_library() {
    let rules = "
context: [note]
ignore: [{ same: user, above: 1 }]
rules:
  - id: slow
    version: 4
    events: [{ as: c, kind: peak }, { as: e, kind: slow, count: { gte: 1 } }]
    relate: [{ linked: uses, from: e, to: c }]
    time: [{ from: c, to: e, max: 5m }]
    cause: c
  - id: twice
    events: [{ as: p, kind: paid, count: { gte: 2 }, span: 1h }]
    relate: [{ same: user, of: [p] }]
    emit: { kind: double, entity: p, keep: [sum, user] }
";
    let topology = "{ links: [[web, uses, db]], dependent: { uses: from } }";
    let events = r#"
{"id": "1", "at": "2026-01-05T10:00:00.250Z", "kind": "peak", "entity": "db", "tags": ["a"], "source": "x"}

{"id": "2", "at": "2026-01-05T19:01:00+09:00", "kind": "slow", "entity": "web"}
{"id": "3", "at": "2026-01-05T10:02:00Z", "kind": "paid", "entity": "s", "values": {"user": "u", "sum": 2.5}}
{"id": "4", "at": "2026-01-05T10:03:00Z", "kind": "other", "entity": "s"}
"#;
    let rules_file = file("json-rules.yaml", rules);
    let topology_file = file("json-topology.yaml", topology);
    let arguments = [
        "run",
        "--json",
        "--rules",
        &rules_file,
        "--topology",
        &topology_file,
    ];
    let (code, text, error) = result(&run_with_input(&arguments, events));
    assert_eq!((code, error.as_str()), (0, ""));
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!({
        "as_of": "2026-01-05T10:03:00Z",
        "incidents": [{
            "causes": [{
                "id": "1", "kind": "peak", "entity": "db", "at": "2026-01-05T10:00:00.250Z",
                "events": ["2"], "weight": null,
            }],
            "tied": 1,
            "events": ["2"],
            "links": [{ "cause": "1", "effect": "2", "rule": "slow", "version": 4 }],
            "prefer_largest": null,
            "weight": null,
        }],
        "impacts": [{ "entity": "db", "lost": [], "dependent": ["web"], "rerouted": [] }],
        "created": [],
        "pending": [],
        "provisional": [],
        "excluded": [],
        "unexplained": ["3", "4"],
        "ignored": [],
        "settings": {},
        "skipped": [],
        "disabled": [],
        "invalid_events": [],
        "warnings": [],
    });
    assert_eq!(found, expected);

    let more = r#"{"id": "5", "at": "2026-01-05T10:04:00Z", "kind": "paid", "entity": "s", "values": {"user": "u"}}"#;
    let events = format!("{events}{more}");
    let (_, text, _) = result(&run_with_input(&arguments, &events));
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        found["ignored"],
        serde_json::json!([{ "field": "value `user`", "value": "u", "events": 2 }])
    );

    let rules = rules.replace("above: 1", "above: 2");
    let rules_file = file("json-rules-2.yaml", &rules);
    let arguments = [
        "run",
        "--json",
        "--rules",
        &rules_file,
        "--topology",
        &topology_file,
    ];
    let (_, text, _) = result(&run_with_input(&arguments, &events));
    let found: Value = serde_json::from_str(&text).unwrap();
    let created = serde_json::json!([{
        "rule": "twice",
        "version": 1,
        "event": {
            "id": "twice#3", "kind": "double", "entity": "s", "at": "2026-01-05T10:04:00Z",
            "values": { "sum": 2.5, "user": "u" },
        },
        "decided_at": "2026-01-05T10:04:00Z",
        "from": { "p": ["3", "5"] },
        "used": false,
    }]);
    assert_eq!(found["created"], created);
}

#[test]
fn every_example_gives_the_report_of_the_library() {
    for name in ["factory", "jobs", "network", "orders", "servers"] {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")).join(name);
        let read = |file: &str| fs::read_to_string(root.join(file));
        let rules = texts_of(&root.join(rules_of(name).split_once('/').unwrap().1));
        let texts = rules.iter().map(|text| ("", text));
        let (rules, _) = RuleSet::from_yaml_files(texts, Functions::new()).unwrap();
        let topology = read("topology.yaml").map_or_else(
            |_| Topology::default(),
            |text| Topology::from_yaml(&text).unwrap(),
        );
        let text = read("events.jsonl").unwrap();
        let events: Vec<Event> = text.lines().map(event).collect();
        let as_of = events.iter().map(Event::at).max().unwrap();
        let correlator = Correlator::new(rules, topology).unwrap();
        let report = correlator.run(events, as_of).unwrap();

        let options = options(name);
        let path = format!("{name}/events.jsonl");
        let arguments = with_options("run", &options, &["--json", &path]);
        let found: Value = serde_json::from_slice(&run(&arguments).stdout).unwrap();
        let texts = |value: &Value, key: &str| -> Vec<String> {
            let list = value.as_array().unwrap().iter();
            list.map(|one| one[key].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(found["as_of"], as_of.to_string());
        assert_eq!(
            found["unexplained"],
            serde_json::json!(report.unexplained())
        );
        let incidents = found["incidents"].as_array().unwrap();
        assert_eq!(incidents.len(), report.incidents().len());
        for (found, incident) in incidents.iter().zip(report.incidents()) {
            let causes: Vec<&str> = incident.causes().iter().map(|cause| cause.id()).collect();
            assert_eq!(texts(&found["causes"], "id"), causes);
            assert_eq!(found["tied"], incident.selected().len());
            assert_eq!(found["events"], serde_json::json!(incident.events()));
            let effects: Vec<&str> = incident.links().iter().map(|link| link.effect()).collect();
            assert_eq!(texts(&found["links"], "effect"), effects);
        }
        let pending = found["pending"].as_array().unwrap();
        assert_eq!(pending.len(), report.pending().len());
        for (found, pending) in pending.iter().zip(report.pending()) {
            let expected = serde_json::json!({
                "rule": pending.rule(),
                "version": pending.version(),
                "until": pending.until().to_string(),
                "from": pending.events(),
            });
            assert_eq!(*found, expected);
        }
        let created = found["created"].as_array().unwrap();
        assert_eq!(created.len(), report.created().len());
        for (found, finding) in created.iter().zip(report.created()) {
            assert_eq!(found["event"]["id"], finding.event().id());
            assert_eq!(found["from"], serde_json::json!(finding.events()));
            assert_eq!(found["used"], finding.is_used());
        }
    }
}

fn event(line: &str) -> Event {
    let entry: Value = serde_json::from_str(line).unwrap();
    let text = |key: &str| entry[key].as_str().unwrap();
    let at = text("at").parse().unwrap();
    let mut event = Event::new(text("id"), text("kind"), text("entity"), at);
    for (name, value) in entry["values"].as_object().into_iter().flatten() {
        event = match value.as_str() {
            Some(text) => event.with_value(name, text),
            None => {
                let number = chainette::Number::new(value.as_f64().unwrap()).unwrap();
                event.with_value(name, number)
            }
        };
    }
    for tag in entry["tags"].as_array().into_iter().flatten() {
        event = event.with_tag(tag.as_str().unwrap());
    }
    match entry["source"].as_str() {
        Some(source) => event.with_source(source),
        None => event,
    }
}

#[test]
fn a_test_lists_the_differences() {
    let options = options("servers");
    let test = |name: &str, expected: &str| {
        let path = file(name, expected);
        let arguments = with_options("test", &options, &["servers/events.jsonl", &path]);
        let (code, text, error) = result(&run(&arguments));
        assert_eq!(error, "");
        (code, text.replace(&path, "FILE"))
    };
    let passed = (0, "FILE: passed\n".to_owned());
    assert_eq!(test("expected-empty.yaml", "{}"), passed);
    let same_time = "created: [{ event: { at: '2026-01-05T18:00:00+09:00' } }, {}]";
    assert_eq!(test("expected-offset.yaml", same_time), passed);
    let different = "
as_of: 2026-01-05T13:00:00Z
incident: []
incidents: [{ causes: [{ id: other }], tied: 1.0, events: [s1] }, { tied: 1 }]
unexplained: [k1, s3, s4, x7, x6]
";
    let lines = "FILE: failed
  incident: the result has no key `incident`
  incidents[0].causes[0].id: expected \"other\", found \"disk-peak-without-batch#k2\"
  incidents[0].events[1]: expected nothing, found \"s2\"
  incidents[1]: expected {\"tied\":1}, found nothing
";
    assert_eq!(
        test("expected-different.yaml", different),
        (3, lines.to_owned())
    );
}

#[test]
fn an_explanation_names_the_first_failed_condition() {
    let options = options("network");
    let explain = |files: &[&str]| {
        let mut all = vec!["network/events.jsonl"];
        all.extend(files);
        let (code, text, error) = result(&run(&with_options("explain", &options, &all)));
        assert_eq!((code, error.as_str()), (0, ""));
        text
    };
    let failed = "rule fault-cuts-off does not match
  satisfied      `fault` selects events with kind `equipment_fault`: f1
  satisfied      `lost` selects events with kind `unreachable`: u3
  satisfied      `lost` occurs between -1m and 10m after `fault`: 2m
  failed         a failure of `fault` cuts off `lost` over links `connected`: `switch-b` does not cut off `switch-d`
  note: `--silent <entity>` evaluates a cause without an event
";
    assert_eq!(explain(&["f1", "u3"]), failed);
    let silent = explain(&["--silent", "switch-c", "u2"]);
    assert!(
        silent.starts_with("rule fault-cuts-off matches\n"),
        "{silent}"
    );
    assert!(!silent.contains("note:"));
    assert_eq!(explain(&["f1", "p1"]), "no rule selects all given events\n");
    let named = explain(&["--rule=line-down", "f1"]);
    let unselected = "  failed         the entries of the rule select all given events: no entry selects f1 (kind `equipment_fault`)\n";
    assert!(named.contains(unselected), "{named}");
    assert!(named.contains("  not evaluated  "));
}

#[test]
fn errors_name_the_file_and_the_line() {
    let rules = file(
        "bad-rules.yaml",
        "rules:\n  - { id: a, events: [], cause: x }\n",
    );
    let events = file(
        "bad-events.jsonl",
        "{\"id\": \"1\", \"at\": \"today\", \"kind\": \"k\", \"entity\": \"e\"}\n\
         {\"id\": \"2\"\n\
         {\"id\": \"3\", \"at\": \"2026-01-05T10:00:00Z\", \"kind\": \"k\", \"entity\": \"e\", \"values\": {\"v\": true}}\n\
         {\"id\": \"4\", \"at\": \"2026-01-05T10:00:00Z\", \"kind\": \"k\", \"entity\": \"e\", \"tag\": \"t\"}\n",
    );
    let (code, text, error) = result(&run(&["check", "--rules", &rules]));
    assert_eq!((code, text.as_str()), (1, ""));
    assert!(error.starts_with(&format!("{rules}:2: ")), "{error}");

    let (code, _, error) = result(&run(&["run", "--rules", "orders/rules.yaml", &events]));
    assert_eq!(code, 1);
    let error = error.replace(&events, "FILE");
    let lines: Vec<&str> = error.lines().collect();
    assert_eq!(lines.len(), 4, "{error}");
    assert!(
        lines[0].starts_with("FILE:1: `at` is `today`: expected a time"),
        "{error}"
    );
    assert!(lines[1].starts_with("FILE:2: column 10: EOF"), "{error}");
    assert_eq!(lines[2], "FILE:3: the value `v` is not a text or a number");
    assert!(lines[3].contains("unknown field `tag`"), "{error}");

    let missing = [
        "check",
        "--rules",
        "network/rules.yaml",
        "--topology",
        "none.yaml",
    ];
    let (code, _, error) = result(&run(&missing));
    assert!(code == 1 && error.starts_with("none.yaml: "), "{error}");
    let without_links = [
        "run",
        "--rules",
        "network/rules.yaml",
        "network/events.jsonl",
    ];
    let (code, _, error) = result(&run(&without_links));
    assert!(
        code == 1 && error.starts_with("network/rules.yaml: "),
        "{error}"
    );
    let unknown = [
        "explain",
        "--rules",
        "orders/rules.yaml",
        "orders/events.jsonl",
        "none",
    ];
    let (code, _, error) = result(&run(&unknown));
    assert_eq!((code, error.as_str()), (1, "event `none` does not exist\n"));
}

#[test]
fn an_invalid_command_line_is_rejected() {
    for (arguments, message) in [
        (&[][..], "a command is missing"),
        (&["apply"], "unknown command `apply`"),
        (&["run", "events.jsonl"], "`--rules` is missing"),
        (&["run", "--rules"], "`--rules` requires a value"),
        (
            &["diff", "a"],
            "`diff` accepts a previous and a current report",
        ),
        (
            &["diff", "--rules=a", "b", "c"],
            "`diff` does not accept the option `--rules`",
        ),
        (
            &["diff", "--as-of=a", "b", "c"],
            "`diff` does not accept the option `--as-of`",
        ),
        (
            &["diff", "-", "-"],
            "only one file can be read from the standard input",
        ),
        (&["impact", "a"], "`--topology` is missing"),
        (
            &["impact", "--topology=a"],
            "`impact` accepts one or more entities",
        ),
        (
            &["impact", "--topology=a", "--rules=b", "c"],
            "`impact` does not accept the option `--rules`",
        ),
        (
            &["impact", "--topology=a", "--as-of=b", "c"],
            "`impact` does not accept the option `--as-of`",
        ),
        (
            &["run", "--rules=a", "--rules=b"],
            "`--rules` is given twice",
        ),
        (
            &["check", "--rules=a", "--json"],
            "`check` does not accept the option `--json`",
        ),
        (
            &["run", "--rules=a", "--as-of=now"],
            "`--as-of now`: expected a time",
        ),
        (
            &["run", "--rules=a", "--max-comparisons=1e6"],
            "`--max-comparisons 1e6`: expected a whole number",
        ),
        (
            &["run", "--rules=a", "--threads=0"],
            "`--threads 0`: expected a whole number greater than 0",
        ),
        (
            &["check", "--rules=a", "--threads=2"],
            "`check` does not accept the option `--threads`",
        ),
        (
            &["test", "--rules=a", "--fail-on-skipped-rules"],
            "`test` does not accept the option `--fail-on-skipped-rules`",
        ),
        (
            &["run", "--rules=a", "--fail-on-skipped-rules=1"],
            "`--fail-on-skipped-rules` does not accept a value",
        ),
        (
            &["check", "--rules=a", "--max-comparisons=1"],
            "`check` does not accept the option `--max-comparisons`",
        ),
        (
            &["run", "--rules=a", "b", "c"],
            "`run` accepts at most one event file",
        ),
        (
            &["test", "--rules=a", "b"],
            "`test` accepts an event file and",
        ),
        (&["explain", "--rules=a"], "`explain` accepts an event file"),
        (
            &["run", "--rules=-"],
            "only one file can be read from the standard input",
        ),
        (
            &["check", "--rules=-", "--settings=-"],
            "only one file can be read from the standard input",
        ),
        (
            &["check", "--rules=a", "--settings=b", "--settings=c"],
            "`--settings` is given twice",
        ),
        (
            &["test", "--rules=a", "-", "-"],
            "only one file can be read",
        ),
    ] {
        let (code, text, error) = result(&run(arguments));
        assert_eq!((code, text.as_str()), (2, ""), "{arguments:?}");
        assert!(error.starts_with(&format!("error: {message}")), "{error}");
    }
    for arguments in [&["--help"][..], &["run", "--help"], &["help"]] {
        let (code, text, _) = result(&run(arguments));
        assert!(code == 0 && text.starts_with("Usage: chainette check"));
    }
    let (code, text, _) = result(&run(&["--version"]));
    assert_eq!(
        (code, text),
        (0, format!("chainette {}\n", env!("CARGO_PKG_VERSION")))
    );
}

#[test]
fn tags_and_sources_are_read() {
    let rules = "
rules:
  - id: twice
    events: [{ as: p, tag: alarm, count: { gte: 2 }, span: 1h }]
    relate: [{ same: entity, of: [p] }]
    emit: { kind: double, entity: p }
";
    let rules = file("tag-rules.yaml", rules);
    let event = |id: &str, more: &str| {
        format!(
            "{{\"id\": \"{id}\", \"at\": \"2026-01-05T10:00:00Z\", \"kind\": \"k\", \"entity\": \"e\", {more}}}\n"
        )
    };
    let run = |events: &str| {
        let output = run_with_input(&["run", "--rules", &rules, "-"], events);
        result(&output).1
    };
    let first = event("1", r#""tags": ["alarm"], "source": "a""#);
    let same = event("2", r#""tags": ["alarm"], "source": "a""#);
    let other = event("3", r#""tags": ["alarm", "x"], "source": "b""#);
    assert!(!run(&format!("{first}{same}")).contains("finding"));
    let found = "finding: twice#1 (double at e, 2026-01-05T10:00:00Z), from 1, 2, 3\n";
    assert_eq!(run(&format!("{first}{same}{other}")), found);
    assert_eq!(run(""), "no results\n");
}

#[test]
fn the_text_output_lists_pending_rules() {
    let output = run(&with_options(
        "run",
        &options("orders"),
        &["orders/events.jsonl"],
    ));
    let (code, text, _) = result(&output);
    let line = "pending: rule paid-not-shipped, until 2026-01-09T09:00:00Z, from p6\n";
    assert!(code == 0 && text.ends_with(line), "{text}");
}

#[test]
fn the_impact_is_listed_for_selected_causes() {
    let rules = "
rules:
  - id: down
    events: [{ as: d, kind: down }, { as: l, kind: lost, count: { gte: 1 } }]
    relate: [{ linked: feeds, from: d, to: l }]
    time: [{ from: d, to: l, max: 5m }]
    cause: d
";
    let events = r#"
{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "down", "entity": "a"}
{"id": "2", "at": "2026-01-05T10:01:00Z", "kind": "lost", "entity": "n01"}
{"id": "3", "at": "2026-01-05T10:01:00Z", "kind": "lost", "entity": "n02"}
{"id": "4", "at": "2026-01-05T10:00:30Z", "kind": "down", "entity": "b"}
{"id": "5", "at": "2026-01-05T11:00:00Z", "kind": "down", "entity": "c"}
{"id": "6", "at": "2026-01-05T11:01:00Z", "kind": "lost", "entity": "n12"}
"#;
    let links: Vec<String> = (1..=12).map(|i| format!("[a, feeds, n{i:02}]")).collect();
    let links = format!(
        "links: [[o, feeds, a], [b, feeds, n01], [c, feeds, n12], {}]",
        links.join(", ")
    );
    let rules = file("impact-rules.yaml", rules);
    let text = |topology: &str| {
        let topology = file("impact-topology.yaml", topology);
        let arguments = ["run", "--rules", &rules, "--topology", &topology];
        let (code, text, error) = result(&run_with_input(&arguments, events));
        assert_eq!((code, error.as_str()), (0, ""));
        let lines = text.lines().filter(|line| line.contains("impact"));
        lines.map(|line| line.trim().to_owned()).collect::<Vec<_>>()
    };
    let names = "n01, n02, n03, n04, n05, n06, n07, n08, n09, n10, ...";
    let expected = [
        format!("impact of a failure: 12 lost ({names})"),
        "impact of a failure: no other entity".to_owned(),
    ];
    assert_eq!(text(&format!("origins: [o]\n{links}")), expected);
    assert_eq!(text(&links), [""; 0]);
}

#[test]
fn the_impact_of_an_entity_is_the_impact_of_the_library() {
    for example in ["network", "servers", "factory"] {
        let path = format!("{example}/topology.yaml");
        let text = fs::read_to_string(Path::new("../../examples").join(&path)).unwrap();
        let topology = Topology::from_yaml(&text).unwrap();
        let entities: Vec<&str> = topology.entities().collect();
        let print = |json: &[&'static str]| {
            let mut arguments = vec!["impact", "--topology", &path];
            arguments.extend(json);
            arguments.extend(&entities);
            let (code, text, error) = result(&run(&arguments));
            assert_eq!((code, error.as_str()), (0, ""));
            text
        };
        let printed: Value = serde_json::from_str(&print(&["--json"])).unwrap();
        let text = print(&[]);
        assert_eq!(text.lines().count(), entities.len());
        for ((entity, line), printed) in entities
            .iter()
            .zip(text.lines())
            .zip(printed["impacts"].as_array().unwrap())
        {
            let impact = topology.impact_of(entity).unwrap();
            let parts = [
                ("lost", impact.lost()),
                ("dependent", impact.dependent()),
                ("rerouted", impact.rerouted()),
            ];
            let mut expected = serde_json::json!({ "entity": entity });
            let mut texts = Vec::new();
            for (name, entities) in parts {
                expected[name] = entities.into();
                if !entities.is_empty() {
                    let (number, all) = (entities.len(), entities.join(", "));
                    texts.push(format!("{number} {name} ({all})"));
                }
            }
            if texts.is_empty() {
                texts.push("no other entity".to_owned());
            }
            assert_eq!(*printed, expected);
            assert_eq!(line, format!("{entity}: {}", texts.join(", ")));
        }
        let mut arguments = with_options("run", &[], &["--json", "--topology", &path]);
        let (rules, events) = (rules_of(example), format!("{example}/events.jsonl"));
        arguments.extend(["--rules", &rules, &events]);
        let report: Value = serde_json::from_str(&result(&run(&arguments)).1).unwrap();
        let mut impacts = report["impacts"].as_array().unwrap().iter();
        let all = printed["impacts"].as_array().unwrap();
        assert!(impacts.all(|impact| all.contains(impact)));
    }
}

#[test]
fn an_impact_is_printed_completely_and_requires_a_known_entity() {
    let names: Vec<String> = (1..=12).map(|i| format!("n{i:02}")).collect();
    let links: Vec<String> = names.iter().map(|n| format!("[a, feeds, {n}]")).collect();
    let links = format!("links: [[o, feeds, a], {}]", links.join(", "));
    let topology = format!("origins: [o]\n{links}");
    let run = |entities: &[&str], topology: &str| {
        let mut arguments = vec!["impact", "--topology", "-"];
        arguments.extend(entities);
        result(&run_with_input(&arguments, topology))
    };
    let expected = format!("n01: no other entity\na: 12 lost ({})\n", names.join(", "));
    assert_eq!(run(&["n01", "a"], &topology), (0, expected, String::new()));
    let error = "-: the topology does not contain the entity `x\\n`\n\
                 -: the topology does not contain the entity `-`\n";
    assert_eq!(
        run(&["x\n", "a", "-"], &topology),
        (1, String::new(), error.to_owned())
    );
    let error = "-: the topology contains neither `dependent` nor a path from an origin\n";
    assert_eq!(run(&["a"], &links), (1, String::new(), error.to_owned()));
}

#[test]
fn skipped_rules_are_listed() {
    let rules = "
rules:
  - id: burst
    version: 3
    events: [{ as: a, kind: alarm, count: { gte: 2 }, span: 9m }]
    emit: { kind: alarm_burst, entity: a }
  - id: quiet
    events: [{ as: s, kind: start }, { as: b, kind: alarm_burst, count: 0 }]
    time: [{ from: s, to: b, max: 9m }]
    emit: { kind: quiet_start, entity: s }
";
    let events = r#"
{"id": "s", "at": "2026-01-05T10:00:00Z", "kind": "start", "entity": "e"}
{"id": "1", "at": "2026-01-05T10:01:00Z", "kind": "alarm", "entity": "e"}
{"id": "2", "at": "2026-01-05T10:02:00Z", "kind": "alarm", "entity": "e"}
"#;
    let rules = file("skipped-rules.yaml", rules);
    let run = |command: &str, options: &[&str], files: &[&str]| {
        let mut arguments = vec![command, "--rules", &rules];
        arguments.extend(options);
        arguments.extend(files);
        result(&run_with_input(&arguments, events))
    };
    let limit = "--max-comparisons=1";

    let (code, text, error) = run("run", &[limit], &[]);
    assert_eq!((code, error.as_str()), (0, ""));
    let lines = "skipped: rule `burst` requires at least 2 comparisons, but the limit is 1
skipped: rule `quiet` depends on skipped rules: `burst`
";
    assert!(
        text.starts_with(lines) && !text.contains("finding"),
        "{text}"
    );
    let (_, text, _) = run("run", &["--max-comparisons", "4"], &[]);
    assert!(text.contains("finding: burst#1") && !text.contains("skipped"));

    let (_, text, _) = run("run", &[limit, "--json"], &[]);
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([
        { "rule": "burst", "version": 3, "max_comparisons": 1, "required_comparisons": 2, "skipped_rules": [] },
        { "rule": "quiet", "version": 1, "max_comparisons": null, "required_comparisons": null, "skipped_rules": ["burst"] },
    ]);
    assert_eq!(found["skipped"], expected);

    let without = file("skipped-1.yaml", "created: []");
    let with = file(
        "skipped-2.yaml",
        "skipped: [{ rule: burst }, { rule: quiet }]",
    );
    let (code, text, _) = run("test", &[limit], &["-", &without]);
    assert_eq!(code, 3);
    assert!(
        text.contains("skipped[0]: expected nothing, found"),
        "{text}"
    );
    let (code, _, _) = run("test", &[limit], &["-", &with]);
    assert_eq!(code, 0);

    let (code, text, _) = run("explain", &[limit], &["-", "1"]);
    let expected = format!("{lines}no rule selects all given events\n");
    assert_eq!((code, text), (0, expected));
    let (code, _, error) = run("explain", &[limit, "--rule=burst"], &["-", "1"]);
    let expected = "rule `burst` requires at least 2 comparisons, but the limit is 1\n";
    assert_eq!((code, error.as_str()), (1, expected));

    let option = "--fail-on-skipped-rules";
    for (command, files) in [("run", &["-"][..]), ("explain", &["-", "1"])] {
        for options in [&[][..], &["--json"]] {
            let (_, expected, _) = run(command, &[&[limit], options].concat(), files);
            let options = [&[limit, option], options].concat();
            let found = run(command, &options, files);
            assert_eq!(found, (4, expected, String::new()), "{command}");
        }
        let (code, _, _) = run(command, &[option], files);
        assert_eq!(code, 0, "{command}");
    }
}

#[test]
fn the_html_report_contains_the_result_without_markup_from_the_input() {
    let topology = r#"
undirected: [wire]
origins: [root]
dependent: { uses: from }
links:
  - [root, wire, "<b>hub</b>"]
  - ["<b>hub</b>", wire, a1]
  - ["<b>hub</b>", wire, a2]
  - ["<b>hub</b>", wire, a3]
  - ["door & gate", uses, a1]
"#;
    let rules = "
rules:
  - id: cut
    events:
      - { as: f, kind: fault, silent: allowed }
      - { as: d, kind: down, count: { gte: 1 } }
    relate: [{ cut_off: wire, from: f, to: d }]
    time: [{ from: f, to: d, max: 5m }]
    cause: f
  - id: twice
    events: [{ as: d, kind: noise, count: { gte: 2 }, span: 1m }]
    emit: { kind: noisy, entity: d, keep: [text] }
";
    let events = r#"
{"id": "f1", "at": "2026-01-05T10:00:00Z", "kind": "fault", "entity": "<b>hub</b>"}
{"id": "d1", "at": "2026-01-05T10:01:00Z", "kind": "down", "entity": "a1"}
{"id": "d2", "at": "2026-01-05T10:02:00Z", "kind": "down", "entity": "a2"}
{"id": "\"><script>", "at": "2026-01-05T10:02:30Z", "kind": "down", "entity": "a3"}
{"id": "n1", "at": "2026-01-05T11:00:00Z", "kind": "noise", "entity": "a1", "values": {"text": "<i>"}}
{"id": "n2", "at": "2026-01-05T11:00:10Z", "kind": "noise", "entity": "a1", "values": {"text": "<i>"}}
{"id": "z1", "at": "2026-01-05T11:30:00Z", "kind": "other", "entity": "nowhere"}
"#;
    let (rules, topology) = (
        file("html.yaml", rules),
        file("html-topology.yaml", topology),
    );
    let page = |name: &str| {
        let path = file(name, "old");
        let options = [
            "run",
            "--rules",
            &rules,
            "--topology",
            &topology,
            "--html",
            &path,
        ];
        let (code, text, error) = result(&run_with_input(&options, events));
        assert_eq!((code, error.as_str()), (0, ""));
        assert!(text.starts_with("incident 1: d1, d2"), "{text}");
        fs::read_to_string(&path).unwrap()
    };
    let html = page("first.html");
    assert_eq!(html, page("second.html"));
    for text in [
        "1 incident explains 3 of 7 events",
        "<h2>fault <span class=\"at\">at</span> &lt;b&gt;hub&lt;/b&gt;</h2>",
        "<title>a1</title>",
        "door &amp; gate",
        "&quot;&gt;&lt;script&gt;",
        "3 entities cut off, 1 entity dependent.",
        "text &lt;i&gt;",
        "<a href=\"#unexplained\">1 unexplained event</a>",
    ] {
        assert!(html.contains(text), "{text}");
    }
    for text in ["<script", "<b>", "<i>", "http://", "https://", "url("] {
        assert!(!html.contains(text), "{text}");
    }
}

#[test]
fn the_value_that_selected_a_cause_is_printed() {
    let rules = "
rules:
  - id: delay
    events: [{ as: s, kind: short }, { as: l, kind: late }]
    relate: [{ same: order, of: [s, l] }]
    time: [{ from: s, to: l, max: 1d }]
    cause: s
    prefer_largest: <items>
";
    let line = |id: &str, kind: &str, items: &str| {
        format!(
            "{{\"id\": \"{id}\", \"at\": \"2026-01-05T10:00:00Z\", \"kind\": \"{kind}\", \"entity\": \"{id}\", \"values\": {{\"order\": 7{items}}}}}\n"
        )
    };
    let events = line("a", "short", ", \"<items>\": 3")
        + &line("b", "short", ", \"<items>\": 900.5")
        + &line("c", "short", ", \"<items>\": 3")
        + &line("d", "late", "");
    let (rules, page) = (file("largest.yaml", rules), file("largest.html", ""));
    let options = ["run", "--rules", &rules, "--html", &page];
    let (code, text, error) = result(&run_with_input(&options, &events));
    assert_eq!((code, error.as_str()), (0, ""));
    let expected = "  selected by the largest <items>: 900.5 (b), 3 (a), 3 (c)\n";
    assert!(text.contains(expected), "{text}");
    let html = fs::read_to_string(&page).unwrap();
    let expected = "Of 3 equal causes, it has the largest &lt;items&gt;: 900.5, followed by 3.";
    assert!(html.contains(expected), "{html}");

    let (_, text, _) = result(&run_with_input(
        &["run", "--rules", &rules, "--json"],
        &events,
    ));
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        found["incidents"][0]["prefer_largest"],
        serde_json::json!({ "value": "<items>", "causes": { "a": 3.0, "b": 900.5, "c": 3.0 } })
    );
}

#[test]
fn the_weights_of_the_causes_are_printed() {
    let rules = "
weights: [{ kinds: [short, late], value: days }]
rules:
  - id: delay
    events: [{ as: s, kind: short }, { as: l, kind: late, count: { gte: 1 } }]
    relate: [{ same: order, of: [s, l] }]
    time: [{ from: s, to: l, max: 1d }]
    cause: s
";
    let line = |id: &str, kind: &str, order: u32, days: u32| {
        format!(
            "{{\"id\": \"{id}\", \"at\": \"2026-01-05T10:00:00Z\", \"kind\": \"{kind}\", \"entity\": \"{id}\", \"values\": {{\"order\": {order}, \"days\": {days}}}}}\n"
        )
    };
    let events = line("a", "short", 1, 1)
        + &line("b", "late", 1, 1)
        + &line("c", "short", 2, 2)
        + &line("d", "short", 2, 30)
        + &line("e", "late", 2, 30);
    let (rules, page) = (file("weights.yaml", rules), file("weights.html", ""));
    let options = ["run", "--rules", &rules, "--html", &page];
    let (code, text, error) = result(&run_with_input(&options, &events));
    assert_eq!((code, error.as_str()), (0, ""));
    let causes: Vec<&str> = text.lines().filter(|line| line.contains("cause")).collect();
    assert_eq!(
        causes,
        [
            "  cause: d (short at d, 2026-01-05T10:00:00Z), weight 9.908, explains e",
            "  other cause: c (short at c, 2026-01-05T10:00:00Z), weight 6.539, explains e",
            "  cause: a (short at a, 2026-01-05T10:00:00Z), weight 2, explains b",
        ]
    );
    let html = fs::read_to_string(&page).unwrap();
    for expected in [
        "Incidents in the order of weight",
        "The weight of the incident is 9.908.",
        "1 of 1, weight 6.539",
    ] {
        assert!(html.contains(expected), "{expected}");
    }

    let options = ["run", "--rules", &rules, "--json"];
    let (_, text, _) = result(&run_with_input(&options, &events));
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(found["incidents"][0]["weight"], 9.908);
    assert_eq!(found["incidents"][0]["causes"][1]["weight"], 6.539);
}

#[test]
fn a_large_incident_is_drawn_in_part() {
    let links: Vec<String> = (0..60)
        .map(|i| format!("[hub, wire, n{i:02}], [n{i:02}, wire, m{i:02}]"))
        .collect();
    let topology = format!(
        "{{ undirected: [wire], origins: [root], links: [[root, wire, hub], {}] }}",
        links.join(", ")
    );
    let rules = "
rules:
  - id: cut
    events: [{ as: f, kind: fault }, { as: d, kind: down, count: { gte: 1 } }]
    relate: [{ cut_off: wire, from: f, to: d }]
    time: [{ from: f, to: d, max: 5m }]
    cause: f
";
    let line = |id: &str, second: usize, kind: &str, entity: &str| {
        format!(
            "{{\"id\": \"{id}\", \"at\": \"2026-01-05T10:00:{second:02}Z\", \"kind\": \"{kind}\", \"entity\": \"{entity}\"}}\n"
        )
    };
    let mut events = line("f", 0, "fault", "hub");
    for i in 0..60 {
        events += &line(&format!("d{i}"), i, "down", &format!("n{i:02}"));
    }
    let (rules, topology) = (
        file("large.yaml", rules),
        file("large-topology.yaml", &topology),
    );
    let path = file("large.html", "");
    let options = [
        "run",
        "--rules",
        &rules,
        "--topology",
        &topology,
        "--html",
        &path,
    ];
    assert_eq!(result(&run_with_input(&options, &events)).0, 0);
    let html = fs::read_to_string(&path).unwrap();
    assert_eq!(html.matches("<div class=\"lane").count(), 24 + 1);
    assert!(html.contains("37 further lines not drawn."));
    assert_eq!(html.matches("<rect x=").count(), 36 + 2);
    assert!(html.contains("120 entities cut off. 86 entities not drawn."));
    assert_eq!(html.matches("<tr>").count(), 60 + 1);
}

#[test]
fn a_report_does_not_replace_an_input_file() {
    let root = directory("kept");
    let rules = root.join("rules");
    let shared = root.join("shared");
    for path in [&rules, &shared] {
        fs::create_dir(path).unwrap();
    }
    fs::write(rules.join("overload.yaml"), RULE).unwrap();
    fs::write(shared.join("start.yaml"), "context: [start]").unwrap();
    fs::write(root.join("events.jsonl"), "").unwrap();
    fs::write(root.join("topology.yaml"), "links: [[a, uses, b]]").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&shared, rules.join("shared")).unwrap();

    let path = |name: &str| root.join(name).to_str().unwrap().to_owned();
    let (rules, topology, events) = (path("rules"), path("topology.yaml"), path("events.jsonl"));
    let run_to = |rules: &str, html: &str| {
        let html = path(html);
        let options = ["--rules", rules, "--topology", &topology, "--html", &html];
        let mut arguments = vec!["run"];
        arguments.extend(options);
        arguments.push(&events);
        let (code, _, error) = result(&run(&arguments));
        (code, error.replace(&html, "HTML").replace(rules, "RULES"))
    };
    let is_input = (1, "`--html HTML` is an input file\n".to_owned());
    for html in [
        "events.jsonl",
        "shared/../events.jsonl",
        "topology.yaml",
        "rules/overload.yaml",
        #[cfg(unix)]
        "shared/start.yaml",
    ] {
        let before = fs::read(root.join(html)).unwrap();
        assert_eq!(run_to(&rules, html), is_input, "{html}");
        assert_eq!(fs::read(root.join(html)).unwrap(), before, "{html}");
    }
    assert_eq!(
        run_to(&path("rules/overload.yaml"), "rules/overload.yaml"),
        is_input
    );

    let inside = "`--html HTML` is inside the directory RULES\n".to_owned();
    assert_eq!(run_to(&rules, "rules/report.html"), (1, inside));
    assert!(!root.join("rules/report.html").exists());

    for _ in 0..2 {
        assert_eq!(run_to(&rules, "report.html"), (0, String::new()));
    }
    assert!(root.join("report.html").is_file());
}

#[test]
fn the_time_of_the_decision_is_printed_if_it_differs() {
    let rules = "
rules:
  - id: overload
    events: [{ as: p, kind: peak }, { as: s, kind: slow }]
    time: [{ from: p, to: s, max: 10m }]
    emit: { kind: overload, entity: p, at: p }
";
    let events = r#"
{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "peak", "entity": "db"}
{"id": "2", "at": "2026-01-05T10:08:00Z", "kind": "slow", "entity": "web"}
"#;
    let rules = file("decided.yaml", rules);
    let (_, text, _) = result(&run_with_input(&["run", "--rules", &rules], events));
    let finding = "finding: overload#1+2 (overload at db, 2026-01-05T10:00:00Z), \
                   decided at 2026-01-05T10:08:00Z, from 1, 2";
    assert!(text.contains(finding), "{text}");
    let (_, text, _) = result(&run_with_input(
        &["run", "--json", "--rules", &rules],
        events,
    ));
    let found: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(found["created"][0]["event"]["at"], "2026-01-05T10:00:00Z");
    assert_eq!(found["created"][0]["decided_at"], "2026-01-05T10:08:00Z");

    let report = file("decided.html", "");
    let options = ["run", "--rules", &rules, "--html", &report];
    assert_eq!(result(&run_with_input(&options, events)).0, 0);
    let page = std::fs::read_to_string(&report).unwrap();
    assert!(page.contains("decided at 2026-01-05 10:08:00"));
}

/// Returns the text of a rule file, or the texts of the rule files in a directory.
fn texts_of(path: &Path) -> Vec<String> {
    if path.is_file() {
        return vec![fs::read_to_string(path).unwrap()];
    }
    let entries = fs::read_dir(path).unwrap();
    entries
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn divided_rules_have_the_result_of_a_single_file() {
    let examples = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    for name in ["factory", "jobs", "network", "orders", "servers"] {
        let mut settings = String::new();
        let mut rules: Vec<String> = Vec::new();
        for text in texts_of(&examples.join(rules_of(name))) {
            let (head, blocks) = text.split_once("rules:\n").unwrap_or((&text, ""));
            let keys = ["context:", "ignore:"].into_iter();
            let start = keys.filter_map(|key| head.find(key)).min();
            settings += &format!("{}\n", start.map_or("", |start| &head[start..]));
            let blocks = blocks.split("  - id: ").skip(1);
            rules.extend(blocks.map(|block| format!("  - id: {block}\n")));
        }
        assert!(rules.len() > 2, "{name}");
        let single = format!("{settings}rules:\n{}", rules.concat());
        let single = file(&format!("single-{name}.yaml"), &single);
        let divided = directory(&format!("divided-{name}"));
        fs::write(divided.join("z-settings.yml"), settings).unwrap();
        for (i, rule) in rules.iter().rev().enumerate() {
            let directory = divided.join(format!("part-{}", i % 2));
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                directory.join(format!("{i}.yaml")),
                format!("rules:\n{rule}"),
            )
            .unwrap();
        }
        let events = format!("{name}/events.jsonl");
        let [one, several] = [single.as_str(), divided.to_str().unwrap()].map(|rules| {
            let mut options = options(name);
            options[1] = rules.to_owned();
            let output = result(&run(&with_options("run", &options, &["--json", &events])));
            assert_eq!(output.0, 0, "{}", output.2);
            output.1
        });
        assert!(one.contains("\"incidents\""));
        assert_eq!(one, several, "{name}");
    }
}

const RULE: &str = "
rules:
  - id: overload
    events: [{ as: p, kind: peak }, { as: s, kind: slow }]
    relate: [{ linked: uses, from: s, to: p }]
    time: [{ from: p, to: s, max: 10m }]
    cause: p
";

#[test]
fn check_lists_the_files_of_a_directory() {
    let root = directory("listed");
    let nested = root.join("team/disk");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    let meta = "meta: { name: Disk, description: \"Slow\\nusers\", owner: storage }";
    fs::write(nested.join("peak.YAML"), format!("{meta}{RULE}")).unwrap();
    fs::write(root.join("shared.yml"), "context: [start]").unwrap();
    for ignored in [
        ".hidden.yaml",
        ".git/config.yaml",
        "notes.md",
        "old.yaml.off",
    ] {
        fs::write(root.join(ignored), "not a rule file").unwrap();
    }
    let path = root.to_str().unwrap();
    let (code, text, error) = result(&run(&["check", "--rules", path]));
    let expected = "\
ROOT/shared.yml: 0 rules
ROOT/team/disk/peak.YAML: 1 rule
  name: Disk
  description: Slow users
  owner: storage
ROOT: 1 rule in 2 files
";
    assert_eq!((code, error.as_str()), (0, ""));
    assert_eq!(text.replace(path, "ROOT").replace('\\', "/"), expected);
}

#[test]
fn errors_in_a_directory_contain_the_path_of_the_file() {
    let root = directory("invalid");
    let path = root.to_str().unwrap();
    let check = |options: &[&str]| {
        let mut arguments = vec!["check", "--rules", path];
        arguments.extend(options);
        let (code, _, error) = result(&run(&arguments));
        assert_eq!(code, 1, "{error}");
        error.replace(path, "ROOT").replace('\\', "/")
    };
    let expected = "ROOT: the directory contains no YAML file\n";
    assert_eq!(check(&[]), expected);
    fs::write(root.join("a.yaml"), "context: [start]").unwrap();
    assert_eq!(check(&[]), "ROOT/a.yaml: no rule is defined\n");
    fs::write(root.join("b.yaml"), "context: [stop]").unwrap();
    assert_eq!(check(&[]), "ROOT: no rule is defined\n");

    fs::write(root.join("b.yaml"), RULE).unwrap();
    let topology = file("without-uses.yaml", "links: [[a, supplies, b]]");
    let error = check(&["--topology", &topology]);
    assert!(
        error.starts_with("ROOT/b.yaml: rule `overload`: "),
        "{error}"
    );

    fs::write(root.join("topology.yaml"), "links: [[a, uses, b]]").unwrap();
    let error = check(&[]);
    let expected = "ROOT/topology.yaml:1: unknown key `links`";
    assert!(error.starts_with(expected), "{error}");
}

#[test]
fn the_topology_can_be_a_directory() {
    let root = directory("topologies");
    let path = root.to_str().unwrap();
    let rules = file("topologies.yaml", RULE);
    let check = || {
        let (code, _, error) = result(&run(&["check", "--rules", &rules, "--topology", path]));
        (code, error.replace(path, "ROOT").replace('\\', "/"))
    };
    let empty = "ROOT: the directory contains no YAML file\n";
    assert_eq!(check(), (1, empty.to_owned()));
    fs::create_dir_all(root.join("north")).unwrap();
    fs::write(root.join("groups.yml"), "groups: { site: { a: [web] } }").unwrap();
    assert_eq!(check().0, 1);
    fs::write(root.join("north/links.yaml"), "links: [[web, uses, db]]").unwrap();
    assert_eq!(check(), (0, String::new()));

    let html = root.join("report.html");
    let events = file("topologies.jsonl", "");
    let html = html.to_str().unwrap();
    let options = ["--topology", path, "--html", html, &events];
    let mut arguments = vec!["run", "--rules", &rules];
    arguments.extend(options);
    let (code, _, error) = result(&run(&arguments));
    assert!(
        code == 1 && error.contains("is inside the directory"),
        "{error}"
    );

    fs::write(root.join("rules.yaml"), RULE).unwrap();
    let (code, error) = check();
    assert!(
        code == 1 && error.starts_with("ROOT/rules.yaml:"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn links_in_a_rule_directory_are_followed_without_a_loop() {
    use std::os::unix::fs::symlink;

    let shared = directory("linked-shared");
    fs::write(shared.join("rule.yaml"), RULE).unwrap();
    let root = directory("linked");
    let path = root.to_str().unwrap();
    symlink(&shared, root.join("shared")).unwrap();
    let (code, text, _) = result(&run(&["check", "--rules", path]));
    assert!(
        code == 0 && text.contains("shared/rule.yaml: 1 rule\n"),
        "{text}"
    );

    symlink(&root, root.join("again")).unwrap();
    let (code, _, error) = result(&run(&["check", "--rules", path]));
    assert_eq!(code, 1);
    assert!(
        error.contains("again: the directory contains itself"),
        "{error}"
    );
}

#[test]
fn errors_in_events_name_the_line_and_can_be_excluded() {
    let rules = file(
        "invalid-events.yaml",
        "
rules:
  - id: slow
    events: [{ as: d, kind: down }, { as: s, kind: slow, count: { gte: 1 } }]
    time: [{ from: d, to: s, max: 10m }]
    cause: d
",
    );
    let line = |id: &str, minute: u8, kind: &str, entity: &str| {
        format!(
            r#"{{"id": "{id}", "at": "2026-01-05T10:0{minute}:00Z", "kind": "{kind}", "entity": "{entity}"}}"#
        )
    };
    let lines = [
        format!("\u{feff}{}", line("1", 0, "down", "db")),
        "{oops".to_owned(),
        line("2", 1, "slow", "web"),
        line("3", 1, " ", " "),
        String::new(),
        line("4", 1, "slow", "a"),
        line("4", 2, "slow", "a"),
        line("", 2, "slow", "a"),
    ];
    let path = file("invalid-events.jsonl", "");
    let mut bytes = lines.join("\n").into_bytes();
    bytes.extend(b"\n\"\xff\"\r\n");
    fs::write(&path, &bytes).unwrap();

    let run = |options: &[&str]| {
        let mut arguments = vec!["run", "--rules", &rules, &path];
        arguments.extend(options);
        result(&run(&arguments))
    };
    let unreadable = [
        (2, "column 2: key must be a string"),
        (9, "the line is not UTF-8"),
    ];
    let invalid = [
        (4, "event `3` has an empty entity"),
        (4, "event `3` has an empty kind"),
        (6, "different events have the id `4`"),
        (7, "different events have the id `4`"),
        (8, "an event of kind `slow` at `a` has an empty id"),
    ];
    let listed = |errors: &[(usize, &str)]| -> String {
        let mut errors = errors.to_vec();
        errors.sort_unstable();
        let lines = errors.iter();
        lines
            .map(|(line, error)| format!("{path}:{line}: {error}\n"))
            .collect()
    };
    assert_eq!(run(&[]), (1, String::new(), listed(&unreadable)));

    let all = listed(&[&unreadable[..], &invalid[..]].concat());
    let page = directory("invalid-events").join("report.html");
    let html = format!("--html={}", page.display());
    let (code, text, errors) = run(&["--skip-invalid", &html]);
    assert_eq!((code, errors), (0, format!("excluded:\n{all}")));
    assert!(text.starts_with("incident 1: 2\n"), "{text}");
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("Excluded: 6 invalid lines of the event file"));

    let (_, text, _) = run(&["--skip-invalid", "--json"]);
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([
        { "id": null, "error": "an event of kind `slow` at `a` has an empty id" },
        { "id": "3", "error": "event `3` has an empty kind" },
        { "id": "3", "error": "event `3` has an empty entity" },
        { "id": "4", "error": "different events have the id `4`" },
    ]);
    assert_eq!(found["invalid_events"], expected);

    let readable: Vec<&String> = [0, 2, 3, 5, 6, 7].map(|index| &lines[index]).to_vec();
    let readable: Vec<&str> = readable.into_iter().map(String::as_str).collect();
    fs::write(&path, readable.join("\n")).unwrap();
    let moved = [
        (3, invalid[0].1),
        (3, invalid[1].1),
        (4, invalid[2].1),
        (5, invalid[3].1),
        (6, invalid[4].1),
    ];
    assert_eq!(run(&[]), (1, String::new(), listed(&moved)));

    fs::write(&path, "{}\n".repeat(250)).unwrap();
    let (code, _, errors) = run(&[]);
    assert_eq!((code, errors.lines().count()), (1, 101));
    assert!(errors.ends_with(&format!("{path}: 150 further errors\n")));
}

#[test]
fn warnings_name_conditions_that_events_cannot_satisfy() {
    let rules = file(
        "warnings.yaml",
        "
rules:
  - id: slow
    version: 2
    events:
      - { as: d, kind: down }
      - { as: s, kind: slow, value: { ms: { gt: 5 } }, count: { gte: 1 } }
    relate: [{ linked: uses, from: s, to: d }]
    time: [{ from: d, to: s, max: 10m }]
    cause: d
",
    );
    let topology = file("warnings-topology.yaml", "links: [[web, uses, db]]");
    let events = r#"
{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "down", "entity": "<DB>"}
{"id": "2", "at": "2026-01-05T10:01:00Z", "kind": "slow", "entity": "web", "values": {"ms": "9"}}
{"id": "3", "at": "2026-01-05T10:02:00Z", "kind": "slow", "entity": "web", "values": {"ms": "8"}}
"#;
    let run = |options: &[&str]| {
        let mut arguments = vec!["run", "--rules", &rules, "--topology", &topology];
        arguments.extend(options);
        result(&run_with_input(&arguments, events))
    };
    let unknown =
        "rule `slow`, entry `d`: the topology does not contain the entity `<DB>` (event `1`)";
    let text_value = "rule `slow`, entry `s`: the value `ms` is a text instead of a number \
                      (2 events, first `2`)";
    let page = directory("warnings").join("report.html");
    let html = format!("--html={}", page.display());
    let (code, text, errors) = run(&[&html]);
    assert_eq!((code, errors), (0, String::new()));
    let expected = format!("warning: {unknown}\nwarning: {text_value}\n");
    assert!(text.starts_with(&expected), "{text}");
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("<a href=\"#warnings\">2 warnings</a>"));
    assert!(page.contains("the entity `&lt;DB&gt;`"));

    let (_, text, _) = run(&["--json"]);
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([
        {
            "rule": "slow", "version": 2, "entry": "d", "kind": "unknown_entity", "rules": null,
            "events": 1, "first_event": "1", "warning": unknown,
        },
        {
            "rule": "slow", "version": 2, "entry": "s", "kind": "text_value", "rules": null,
            "events": 2, "first_event": "2", "warning": text_value,
        },
    ]);
    assert_eq!(found["warnings"], expected);
}

#[test]
fn a_warning_names_all_rules_that_match_the_same_event() {
    let rules = file(
        "unique-match.yaml",
        "
rules:
  - unique_match:
      - { id: b, events: [{ as: o, kind: order }], emit: { kind: x, entity: o } }
      - { id: a, events: [{ as: o, kind: order }], emit: { kind: y, entity: o } }
",
    );
    let event = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "order", "entity": "shop"}"#;
    let run = |options: &[&str]| {
        let mut arguments = vec!["run", "--rules", &rules];
        arguments.extend(options);
        result(&run_with_input(&arguments, event))
    };
    let warning =
        "rules `b`, `a`: several rules of `unique_match` match the same event (event `1`)";
    let (code, text, _) = run(&[]);
    assert_eq!(code, 0);
    assert!(text.starts_with(&format!("warning: {warning}\n")), "{text}");
    let (_, text, _) = run(&["--json"]);
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([{
        "rule": "b", "version": 1, "entry": null, "kind": "multiple_matches", "rules": ["b", "a"],
        "events": 1, "first_event": "1", "warning": warning,
    }]);
    assert_eq!(found["warnings"], expected);
}

#[test]
fn an_event_in_the_future_requires_the_time_of_the_evaluation() {
    let rules = file(
        "future.yaml",
        "
rules:
  - id: no-reply
    events: [{ as: a, kind: ask }, { as: r, kind: reply, count: 0 }]
    relate: [{ same: entity, of: [a, r] }]
    time: [{ from: a, to: r, max: 1h }]
    emit: { kind: no_reply, entity: a }
",
    );
    let line = |id: &str, at: &str, kind: &str| {
        format!(r#"{{"id": "{id}", "at": "{at}", "kind": "{kind}", "entity": "x"}}"#)
    };
    let asked = line("a", "2026-01-05T10:00:00Z", "ask");
    let events = |other: &str| file("future.jsonl", &format!("{asked}\n{other}\n"));
    let far = ["z", "y"].map(|id| line(id, "2999-01-05T10:00:00Z", "other"));
    let far = events(&far.join("\n"));
    let message = format!(
        "{far}:2: event `z` has the time 2999-01-05T10:00:00Z, which is in the future. Correct \
         the event, or set `--as-of` to the time up to which the events are complete\n"
    );
    for command in ["run", "explain"] {
        let output = result(&run(&[command, "--rules", &rules, &far]));
        assert_eq!(output, (1, String::new(), message.clone()));
    }
    let expected = file("future-expected.yaml", "created: []");
    let output = result(&run(&["test", "--rules", &rules, &far, &expected]));
    assert_eq!(output, (1, String::new(), message));

    let as_of = "--as-of=2026-01-05T10:30:00Z";
    let (code, text, _) = result(&run(&["run", "--rules", &rules, as_of, &far]));
    assert!(
        code == 0 && text.starts_with("pending: rule no-reply"),
        "{text}"
    );

    let now = std::time::SystemTime::now();
    let at = |minutes| Timestamp::from(now) + TimeSpan::from_mins(minutes);
    for (minutes, code) in [(-1, 0), (3, 0), (10, 1)] {
        let near = events(&line("z", &at(minutes).to_string(), "other"));
        let output = run(&["run", "--rules", &rules, &near]);
        assert_eq!(result(&output).0, code, "{minutes}");
    }
}

#[test]
fn texts_of_events_cannot_change_the_display() {
    let rules = file(
        "display.yaml",
        "rules: [{ id: r, events: [{ as: a, kind: ask }], emit: { kind: z, entity: a } }]",
    );
    let id = r"1\nincident 9: x\u001b[31m\u202e\u2028한글";
    let shown = r"1\nincident 9: x\u{1b}[31m\u{202e}\u{2028}한글";
    let line = |kind: &str| {
        format!(
            r#"{{"id": "{id}", "at": "2026-01-05T10:00:00Z", "kind": "{kind}", "entity": "x"}}"#
        )
    };
    let events = file("display.jsonl", &line("ask"));
    let (_, text, _) = result(&run(&["run", "--rules", &rules, &events]));
    let at = "2026-01-05T10:00:00Z";
    assert_eq!(
        text,
        format!("finding: r#{shown} (z at x, {at}), from {shown}\n")
    );
    let (_, text, _) = result(&run(&["explain", "--rules", &rules, &events]));
    assert!(
        text.lines().count() == 2 && text.ends_with(&format!("{shown}\n")),
        "{text}"
    );

    let limited = file(
        "display-limit.yaml",
        r#"rules: [{ id: r, events: [{ as: a, kind: ask, value: { "v\nw": { gt: 1 } } }], emit: { kind: z, entity: a } }]"#,
    );
    let explain = run(&[
        "explain",
        "--rules",
        &limited,
        "--rule",
        "r",
        &events,
        "1\nincident 9: x\u{1b}[31m\u{202e}\u{2028}한글",
    ]);
    let (_, text, error) = result(&explain);
    assert!(
        text.contains(r"v\nw") && !text.contains("v\nw"),
        "{text}{error}"
    );

    let events = file("display.jsonl", &line(""));
    let (code, _, error) = result(&run(&["run", "--rules", &rules, &events]));
    assert_eq!(
        (code, error),
        (
            1,
            format!("{events}:1: event `{shown}` has an empty kind\n")
        )
    );
}

#[test]
fn excluded_results_are_listed_with_the_reason() {
    let rules = file(
        "exceptions.yaml",
        "
exceptions:
  - { entities: [test-1], reason: <test> machine }
rules:
  - { id: full, version: 3, events: [{ as: d, kind: full }], emit: { kind: disk_full, entity: d } }
",
    );
    let events = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "full", "entity": "test-1"}"#;
    let page = directory("exceptions").join("report.html");
    let html = format!("--html={}", page.display());
    let (code, text, errors) = result(&run_with_input(&["run", "--rules", &rules, &html], events));
    assert_eq!((code, errors), (0, String::new()));
    assert_eq!(
        text,
        "excluded: rule full at test-1, 2026-01-05T10:00:00Z, from 1, reason: <test> machine\n"
    );
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("<a href=\"#excluded\">1 excluded result</a>"));
    assert!(page.contains("<td>full</td><td>test-1</td><td>&lt;test&gt; machine</td><td>1</td>"));

    let (_, text, _) = result(&run_with_input(
        &["run", "--rules", &rules, "--json"],
        events,
    ));
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([{
        "rule": "full", "version": 3, "reason": "<test> machine", "entity": "test-1",
        "at": "2026-01-05T10:00:00Z", "events": ["1"],
    }]);
    assert_eq!(found["excluded"], expected);
    assert_eq!(found["created"], serde_json::json!([]));

    let (_, text, _) = result(&run_with_input(&["check", "--rules", &rules], ""));
    assert!(
        text.ends_with("exceptions.yaml: 1 rule, 1 exception\n"),
        "{text}"
    );
}

#[test]
fn provisional_results_are_listed_with_the_time_of_the_decision() {
    let rules = file(
        "provisional.yaml",
        "
rules:
  - id: aborted
    version: 2
    provisional: true
    events: [{ as: a, kind: job_aborted }, { as: c, kind: job_completed, count: 0 }]
    relate: [{ same: job, of: [a, c] }]
    time: [{ from: a, to: c, max: 1h }]
    emit: { kind: aborted_job, entity: a, at: a, keep: [job] }
",
    );
    let events = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "job_aborted", "entity": "server-1", "values": {"job": "<A>"}}"#;
    let page = directory("provisional").join("report.html");
    let html = format!("--html={}", page.display());
    let (code, text, errors) = result(&run_with_input(&["run", "--rules", &rules, &html], events));
    assert_eq!((code, errors), (0, String::new()));
    assert_eq!(
        text,
        "provisional: aborted#1 (aborted_job at server-1, 2026-01-05T10:00:00Z), \
         until 2026-01-05T11:00:00Z, from 1\n\
         pending: rule aborted, until 2026-01-05T11:00:00Z, from 1\n\
         unexplained: 1 (job_aborted at server-1, 2026-01-05T10:00:00Z)\n"
    );
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("<a href=\"#provisional\">1 provisional result</a>"));
    assert!(page.contains("<section id=\"provisional\">"));
    let created = "aborted_job <span class=\"at\">at</span> server-1<br>\
                   <span class=\"soft\">job &lt;A&gt;</span></td><td>aborted</td>";
    assert!(page.contains(created), "{page}");

    let run = ["run", "--rules", &rules, "--json"];
    let (_, text, _) = result(&run_with_input(&run, events));
    let found: Value = serde_json::from_str(&text).unwrap();
    let expected = serde_json::json!([{
        "rule": "aborted", "version": 2,
        "event": {
            "id": "aborted#1", "kind": "aborted_job", "entity": "server-1",
            "at": "2026-01-05T10:00:00Z", "values": { "job": "<A>" },
        },
        "until": "2026-01-05T11:00:00Z", "from": { "a": ["1"], "c": [] },
    }]);
    assert_eq!(found["provisional"], expected);
    assert_eq!(found["created"], serde_json::json!([]));
}

#[test]
fn an_explanation_is_printed_as_json_and_for_one_result() {
    let rules = file(
        "explain-values.yaml",
        "
rules:
  - id: repeated-failure
    events:
      - { as: last, kind: job_failed }
      - { as: earlier, kind: job_failed, count: { gte: 2 } }
    relate: [{ same: entity, of: [last, earlier] }]
    time: [{ from: earlier, to: last, min: 1s, max: 10m }]
    emit: { kind: unstable_job, entity: last }
  - id: open
    provisional: true
    events: [{ as: a, kind: job_failed }, { as: c, kind: job_completed, count: 0 }]
    relate: [{ same: entity, of: [a, c] }]
    time: [{ from: a, to: c, max: 1h }]
    emit: { kind: open_job, entity: a }
",
    );
    let line = |id: i32| {
        format!(
            r#"{{"id": "{id}", "at": "2026-01-05T10:0{}:00Z", "kind": "job_failed", "entity": "a"}}"#,
            2 * (id - 1)
        ) + "\n"
    };
    let events: String = (1..=4).map(line).collect();
    let explain = |options: &[&str], ids: &[&str]| {
        let mut arguments = vec!["explain", "--rules", &rules];
        arguments.extend(options);
        arguments.push("-");
        arguments.extend(ids);
        result(&run_with_input(&arguments, &events))
    };
    let values = |options: &[&str], ids: &[&str]| -> Value {
        let (code, text, error) = explain(options, ids);
        assert_eq!((code, error.as_str()), (0, ""));
        serde_json::from_str(&text).unwrap()
    };
    let found = values(&["--json", "--result", "repeated-failure#4"], &[]);
    assert_eq!(found["as_of"], "2026-01-05T10:06:00Z");
    let explanation = &found["explanations"][0];
    assert_eq!(explanation["result"], "repeated-failure#4");
    assert_eq!(explanation["until"], Value::Null);
    let from = serde_json::json!({ "earlier": ["1", "2", "3"], "last": ["4"] });
    assert_eq!(explanation["from"], from);
    let count = serde_json::json!({
        "type": "count", "entries": ["earlier"], "state": "satisfied",
        "expected": { "gte": 2 }, "found": { "count": 3 },
        "text": "`earlier` has at least 2 events: 3 events",
    });
    assert_eq!(explanation["conditions"][4], count);

    let (code, text, _) = explain(&["--result=open#4"], &[]);
    let note = "  note: a later event can change this result until 2026-01-05T11:06:00Z\n";
    assert!(code == 0 && text.starts_with("rule open matches\n") && text.ends_with(note));

    let found = values(&["--json"], &["2"]);
    let rules: Vec<_> = found["explanations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (one["rule"].as_str().unwrap(), one["matches"].as_bool()))
        .collect();
    assert_eq!(
        rules,
        [("open", Some(false)), ("repeated-failure", Some(true))]
    );
    let found = values(&["--json", "--rule=open"], &["2"]);
    assert_eq!(found["explanations"].as_array().unwrap().len(), 1);
    let found = values(&["--json", "--max-comparisons=1"], &["2"]);
    assert_eq!(found["skipped"][1]["rule"], "repeated-failure");

    let (code, text, error) = explain(&["--result", "2", "--json"], &[]);
    assert_eq!((code, text.as_str()), (1, ""));
    assert_eq!(error, "result `2` does not exist\n");
    for (options, ids, other) in [
        (&["--result=x", "--rule=open"][..], &[][..], "`--rule`"),
        (&["--result=x", "--silent=a"], &[], "`--silent`"),
        (&["--result=x"], &["2"], "the ids of events"),
    ] {
        let (code, _, error) = explain(options, ids);
        let expected = format!("error: `--result` cannot be combined with {other}\n");
        assert!(code == 2 && error.starts_with(&expected), "{error}");
    }
}

#[test]
fn the_differences_between_two_reports_are_printed() {
    let rules = file(
        "diff.yaml",
        "rules:
  - id: failure
    events: [{ as: f, kind: failed, count: { gte: 1 }, span: 1h }]
    relate: [{ same: entity, of: [f] }]
    emit: { kind: failure, entity: f }
  - id: stop
    events: [{ as: s, kind: stopped }]
    emit: { kind: stop, entity: s }
",
    );
    let report = |name: &str, minutes: &[(&str, u32, &str)]| {
        let events = minutes.iter().map(|(id, minute, kind)| {
            let at = format!("2026-01-05T10:{minute:02}:00Z");
            let event = serde_json::json!({ "id": id, "at": at, "kind": kind, "entity": "j" });
            format!("{event}\n")
        });
        let events: String = events.collect();
        let options = ["run", "--rules", &rules, "--json", "--as-of"];
        let output = run_with_input(&[&options[..], &["2026-01-05T11:00:00Z"]].concat(), &events);
        let (code, text, error) = result(&output);
        assert_eq!((code, error.as_str()), (0, ""));
        file(name, &text)
    };
    let previous = report(
        "diff-previous.json",
        &[("a\u{7}", 5, "failed"), ("s", 6, "stopped")],
    );
    let late = [
        ("late", 1, "failed"),
        ("a\u{7}", 5, "failed"),
        ("t", 7, "stopped"),
    ];
    let current = report("diff-current.json", &late);
    let text = "\
results: 1 added, 1 changed, 0 unchanged, 1 removed
  added: stop#t
  changed: failure#a\\u{7} -> failure#late, parts: id, at, events, decided_at
  removed: stop#s, the current report does not contain s
incidents: 0 added, 0 changed, 0 unchanged, 0 removed
";
    let (code, found, error) = result(&run(&["diff", &previous, &current]));
    assert_eq!((code, error.as_str()), (0, ""));
    assert_eq!(found, text);

    let input = fs::read_to_string(&previous).unwrap();
    let output = run_with_input(&["diff", "--json", "-", &current], &input);
    let found: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(found["results"]["added"], serde_json::json!(["stop#t"]));
    assert_eq!(found["results"]["removed"][0]["type"], "missing_events");
    assert_eq!(found["results"]["removed"][0]["events"][0], "s");

    let version = |name: &str, version: u32| {
        let event = serde_json::json!({
            "id": "r#a", "kind": "k", "entity": "e", "at": "2026-01-05T10:00:00Z",
        });
        let result = serde_json::json!({
            "rule": "r", "version": version, "event": event, "from": {},
        });
        let report = serde_json::json!({ "as_of": "2026-01-05T11:00:00Z", "created": [result] });
        file(name, &report.to_string())
    };
    let (first, second) = (version("diff-1.json", 1), version("diff-2.json", 2));
    let (_, found, _) = result(&run(&["diff", &first, &second]));
    assert_eq!(found.lines().nth(1), Some("  changed: r#a, parts: version"));

    let invalid = file("diff-invalid.json", "{\n}");
    let (code, found, error) = result(&run(&["diff", &invalid, &current]));
    assert_eq!((code, found.as_str()), (1, ""));
    assert_eq!(
        error,
        format!("{invalid}: missing field `as_of` at line 2 column 1\n")
    );
    let earlier = file("diff-earlier.json", "{\"as_of\": \"2026-01-05T09:00:00Z\"}");
    let (code, _, error) = result(&run(&["diff", &previous, &earlier]));
    assert_eq!(code, 1);
    assert!(error.starts_with("`as_of` of the previous report is 2026-01-05T11:00:00Z"));
}

const JOBS: &str = "settings:
  job_limit: 5m
  retries: 2
rules:
  - id: long-job
    events: [{ as: start, kind: started }, { as: end, kind: finished, count: 0 }]
    relate: [{ same: job, of: [start, end] }]
    time: [{ from: start, to: end, max: $job_limit }]
    emit: { kind: long_job, entity: start }
  - id: short-job
    events: [{ as: start, kind: started }, { as: end, kind: finished }]
    relate: [{ same: job, of: [start, end] }]
    time: [{ from: start, to: end, max: $job_limit }]
    emit: { kind: short_job, entity: start }
  - id: retried
    events: [{ as: r, kind: retry, count: { gte: $retries }, span: 1h }]
    emit: { kind: retried, entity: r }
";

#[test]
fn settings_change_the_limits_of_the_rules() {
    let rules = file("settings-jobs.yaml", JOBS);
    let settings = file("settings-north.yaml", "job_limit: 420s\n");
    let events = file(
        "settings-events.jsonl",
        r#"{"id":"a","at":"2026-01-05T10:00:00Z","kind":"started","entity":"m","values":{"job":"1"}}
{"id":"b","at":"2026-01-05T10:06:00Z","kind":"finished","entity":"m","values":{"job":"1"}}
"#,
    );
    let (rules, settings, events) = (rules.as_str(), settings.as_str(), events.as_str());
    let default = ["run", "--rules", rules, "--as-of", "2026-01-05T11:00:00Z"];
    let north = [&default[..], &["--settings", settings]].concat();
    for (arguments, expected, limit) in [
        (&default[..], "long-job#a", "5m"),
        (&north, "short-job#a+b", "7m"),
    ] {
        let (code, text, _) = result(&run(&[arguments, &[events]].concat()));
        assert_eq!(code, 0);
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[0].starts_with(&format!("finding: {expected} ")),
            "{text}"
        );
        assert!(
            text.ends_with(&format!(
                "setting: job_limit = {limit}\nsetting: retries = 2\n"
            )),
            "{text}"
        );

        let page = file("settings.html", "");
        let (_, json, _) = result(&run(
            &[arguments, &["--json", "--html", &page, events]].concat()
        ));
        assert!(
            json.contains(&format!(
                "\"job_limit\": \"{limit}\",\n    \"retries\": 2\n"
            )),
            "{json}"
        );
        let page = fs::read_to_string(page).unwrap();
        assert!(
            page.contains(&format!("<td>job_limit</td><td>{limit}</td>")),
            "{page}"
        );

        let expected = file(
            "settings-expected.yaml",
            &format!("settings: {{ job_limit: {limit} }}\n"),
        );
        let mut test = arguments.to_vec();
        test[0] = "test";
        assert_eq!(
            run(&[&test[..], &[events, &expected]].concat())
                .status
                .code(),
            Some(0)
        );
        let mut explain = arguments.to_vec();
        explain[0] = "explain";
        let (_, text, _) = result(&run(
            &[&explain[..], &["--rule", "short-job", events, "a"]].concat()
        ));
        assert!(
            text.contains(&format!("within {limit}")) || text.contains(limit),
            "{text}"
        );
    }
    let (_, text, _) = result(&run(&[
        "run",
        "--rules",
        rules,
        file("settings-none.jsonl", "").as_str(),
    ]));
    assert_eq!(
        text,
        "no results\nsetting: job_limit = 5m\nsetting: retries = 2\n"
    );

    let checked =
        |arguments: &[&str]| result(&run(&[&["check", "--rules", rules], arguments].concat()));
    let topology = file("settings-topology.yaml", "links: []\n");
    for topology in [&[][..], &["--topology", &topology]] {
        let (_, text, _) = checked(topology);
        assert_eq!(
            text,
            format!("{rules}: 3 rules\n  setting: job_limit = 5m\n  setting: retries = 2\n")
        );
        let (_, text, _) = checked(&[topology, &["--settings", settings]].concat());
        assert_eq!(
            text,
            format!(
                "{rules}: 3 rules\n  setting: job_limit = 7m, 5m by default\n  setting: retries = 2\n"
            )
        );
    }
}

#[test]
fn errors_in_settings_have_a_position() {
    let rules = file("settings-errors.yaml", JOBS);
    let broken = file(
        "settings-broken.yaml",
        &JOBS.replace("max: $job_limit", "max: $x"),
    );
    let unknown = file("settings-unknown.yaml", "job_limit: 7m\nlimit: 7m\n");
    let invalid = file("settings-invalid.yaml", "job_limit: soon\n");
    let checked = |rules: &str, settings: &str| {
        let (code, _, text) = result(&run(&["check", "--rules", rules, "--settings", settings]));
        assert_eq!(code, 1);
        text
    };
    assert_eq!(
        checked(&rules, &unknown),
        format!("{unknown}:2: the rule files do not define the setting `limit`\n")
    );
    let text = checked(&broken, &invalid);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert!(lines[0].starts_with(&format!("{broken}:2: the setting `job_limit` is not used")));
    assert!(lines[3].starts_with(&format!("{invalid}:1: expected a number, or an integer")));
    assert!(checked(&rules, "missing.yaml").starts_with("missing.yaml: "));

    let events = file("settings-output.jsonl", "");
    fs::write(&unknown, "job_limit: 7m\n").unwrap();
    let output = run(&[
        "run",
        "--rules",
        &rules,
        "--settings",
        &unknown,
        "--html",
        &unknown,
        &events,
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        fs::read_to_string(&unknown)
            .unwrap()
            .starts_with("job_limit")
    );
}

#[test]
fn an_explanation_starts_with_the_skipped_rules() {
    let rules = file(
        "explain-skipped.yaml",
        "rules:
  - id: started
    events: [{ as: s, kind: start }]
    emit: { kind: started, entity: s }
  - id: twice
    events: [{ as: s, kind: start }, { as: t, kind: start }]
    time: [{ from: s, to: t, max: 1h }]
    emit: { kind: twice, entity: s }
",
    );
    let events = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "start", "entity": "e"}"#;
    let arguments = [
        "explain",
        "--rules",
        &rules,
        "--max-comparisons=1",
        "-",
        "1",
    ];
    let (code, text, _) = result(&run_with_input(&arguments, events));
    assert_eq!(code, 0);
    let expected = "skipped: rule `twice` requires at least 2 comparisons, but the limit is 1
rule started matches";
    assert!(text.starts_with(expected), "{text}");
}

#[test]
fn disabled_rules_are_listed() {
    let rules = file(
        "disabled.yaml",
        "
rules:
  - { id: old, version: 3, enabled: false, events: [{ as: d, kind: full }], emit: { kind: disk_full, entity: d } }
  - { id: new, events: [{ as: d, kind: full }], emit: { kind: disk_full, entity: d } }
",
    );
    let events = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "full", "entity": "a"}"#;
    let run = |arguments: &[&str]| {
        let mut all = arguments.to_vec();
        all.extend(["--rules", &rules]);
        let (code, text, errors) = result(&run_with_input(&all, events));
        assert_eq!((code, errors), (0, String::new()));
        text
    };
    let page = directory("disabled").join("report.html");
    let html = format!("--html={}", page.display());
    let text = run(&["run", &html]);
    assert!(text.starts_with("finding: "), "{text}");
    assert!(text.ends_with("\ndisabled: rule `old`\n"), "{text}");
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("<h2>Disabled rules</h2>"));
    assert!(page.contains("<td>old</td><td>3</td>"));

    let expected = serde_json::json!([{ "rule": "old", "version": 3 }]);
    for arguments in [&["run", "--json"][..], &["explain", "--json", "-"]] {
        let found: Value = serde_json::from_str(&run(arguments)).unwrap();
        assert_eq!(found["disabled"], expected);
    }
    let text = run(&["explain", "-", "1"]);
    assert!(text.starts_with("rule new matches\n"), "{text}");
    assert!(text.ends_with("\ndisabled: rule `old`\n"), "{text}");
    let text = run(&["check"]);
    assert!(
        text.ends_with(".yaml: 2 rules\n  disabled: old\n"),
        "{text}"
    );

    let arguments = ["explain", "--rules", &rules, "--rule", "old", "-"];
    let (code, text, errors) = result(&run_with_input(&arguments, events));
    assert_eq!((code, text.as_str()), (1, ""));
    assert!(errors.contains("rule `old` is disabled"), "{errors}");
}

#[test]
fn the_number_of_all_events_is_part_of_each_output() {
    let rules = file(
        "listed.yaml",
        "
exceptions: [{ entities: [press-2], reason: test machine }]
rules:
  - id: repeated-jam
    events:
      - { as: first, kind: jam }
      - { as: more, kind: jam, count: { gte: 3 }, max_listed_events: 2 }
    relate: [{ same: entity, of: [first, more] }]
    time: [{ from: first, to: more, max: 10m }]
    emit: { kind: unstable_press, entity: first, at: first }
",
    );
    let events: Vec<String> = (0..10)
        .map(|i| {
            let (entity, minute) = (1 + i / 5, i % 5);
            format!(
                r#"{{"id": "j{i}", "at": "2026-01-05T10:0{minute}:00Z", "kind": "jam", "entity": "press-{entity}"}}"#
            )
        })
        .collect();
    let run = |arguments: &[&str]| {
        let mut all = arguments.to_vec();
        all.extend(["--rules", &rules]);
        let (code, text, errors) = result(&run_with_input(&all, &events.join("\n")));
        assert_eq!((code, errors), (0, String::new()));
        text
    };
    let page = directory("listed").join("report.html");
    let html = format!("--html={}", page.display());
    let text = run(&["run", &html]);
    let from = "from j0, j1, j2 (more: 4 events in total)\n";
    assert!(text.contains(from), "{text}");
    let from = "from j5, j6, j7 (more: 4 events in total), reason: test machine\n";
    assert!(text.contains(from), "{text}");
    assert!(!text.contains("unexplained"), "{text}");
    let page = fs::read_to_string(page).unwrap();
    assert!(page.contains("<td>j0, j1, j2 (more: 4 events in total)</td>"));
    assert!(page.contains("<td>j5, j6, j7 (more: 4 events in total)</td>"));

    let count = serde_json::json!({ "more": 4 });
    let found: Value = serde_json::from_str(&run(&["run", "--json"])).unwrap();
    for part in ["created", "excluded"] {
        assert_eq!(found[part][0]["count"], count, "{part}");
    }
    let explain = ["explain", "--result", "repeated-jam#j0"];
    let found: Value =
        serde_json::from_str(&run(&[&explain[..], &["--json", "-"]].concat())).unwrap();
    assert_eq!(found["explanations"][0]["count"], count);
    let text = run(&[&explain[..], &["-"]].concat());
    assert!(text.contains("j1, j2, 2 of 4 events"), "{text}");
}
