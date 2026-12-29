#![cfg(feature = "json")]

use chainette::{Event, EventError, EventFile, EventFileProblem, Number, Timestamp};

fn line(id: &str, kind: &str, entity: &str) -> String {
    format!(
        r#"{{"id": "{id}", "at": "2026-01-05T10:00:00Z", "kind": "{kind}", "entity": "{entity}"}}"#
    )
}

#[test]
fn all_keys_of_an_event_are_read() {
    let text = r#"{"id": "1", "at": "2026-01-05T19:00:00.5+09:00", "kind": "slow", "entity": "web",
        "tags": ["b", "a"], "values": {"user": "7", "ms": 7, "ratio": -0.5}, "source": "s"}"#;
    let file = EventFile::from_json(text.replace('\n', " ").as_bytes());
    let number = |value| Number::new(value).unwrap();
    let event = Event::new(
        "1",
        "slow",
        "web",
        Timestamp::from_millis(1_767_607_200_500),
    )
    .with_tag("a")
    .with_tag("b")
    .with_value("user", "7")
    .with_value("ms", number(7.0))
    .with_value("ratio", number(-0.5))
    .with_source("s");
    assert_eq!(file.events(), [event]);
    assert_eq!(file.unreadable(), []);
}

#[test]
fn an_unreadable_line_does_not_affect_other_lines() {
    let with = |other: &str| line("x", "slow", "web").replace('}', &format!(", {other}}}"));
    let json = |column, message: &str| EventFileProblem::Json {
        column,
        message: message.to_owned(),
    };
    let unknown = "unknown field `host`, expected one of `id`, `at`, `kind`, `entity`, `tags`, \
                   `values`, `source`";
    let cases = [
        (
            line("x", "slow", "web").replace("10:00:00Z", "10:00:00"),
            EventFileProblem::Time("2026-01-05T10:00:00".to_owned()),
            "`at` is `2026-01-05T10:00:00`: expected a time with an offset, such as \
             2026-01-05T10:00:00Z",
        ),
        (
            with(r#""values": {"up": true}"#),
            EventFileProblem::ValueType("up".to_owned()),
            "the value `up` is not a text or a number",
        ),
        (
            with(r#""values": {"none": null}"#),
            EventFileProblem::ValueType("none".to_owned()),
            "the value `none` is not a text or a number",
        ),
        (
            r#"{"id": "x"}"#.to_owned(),
            json(11, "missing field `at`"),
            "column 11: missing field `at`",
        ),
        (
            r#"{"host": "x"}"#.to_owned(),
            json(7, unknown),
            &format!("column 7: {unknown}"),
        ),
    ];
    let mut text = vec![line("first", "slow", "web")];
    text.extend(cases.iter().map(|(line, ..)| line.clone()));
    text.push(line("last", "slow", "web"));
    let file = EventFile::from_json(text.join("\n").as_bytes());

    let read: Vec<_> = file
        .iter()
        .map(|(line, event)| (line, event.id()))
        .collect();
    assert_eq!(read, [(1, "first"), (7, "last")]);
    assert_eq!(file.unreadable().len(), cases.len());
    for ((number, (_, problem, text)), error) in (2..).zip(&cases).zip(file.unreadable()) {
        assert_eq!((error.line(), error.problem()), (number, problem));
        assert_eq!(error.to_string(), format!("line {number}: {text}"));
    }
}

#[test]
fn empty_lines_and_a_byte_order_mark_are_accepted() {
    let text = format!(
        "\u{feff}{}\r\n\n  \t\r\n{}\n",
        line("1", "slow", "web"),
        line("2", "slow", "web")
    );
    let file = EventFile::from_json(text.as_bytes());
    let numbers: Vec<usize> = file.iter().map(|(line, _)| line).collect();
    assert_eq!((numbers, file.unreadable()), (vec![1, 4], &[][..]));

    let file = EventFile::from_json(b"\n\"\xff\"\n");
    assert_eq!(file.unreadable()[0].line(), 2);
    assert_eq!(file.unreadable()[0].problem(), &EventFileProblem::NotUtf8);
    assert_eq!(EventFile::from_json(b""), EventFile::default());
}

#[test]
fn errors_of_events_are_assigned_to_their_lines() {
    let text = [
        line("1", "slow", "web"),
        line("2", " ", ""),
        line("3", "slow", "a"),
        "{".to_owned(),
        line("3", "slow", "b"),
        line("", "slow", "c"),
        line(" ", "slow", "d"),
    ];
    let file = EventFile::from_json(text.join("\n").as_bytes());
    let duplicate = EventError::DuplicateId("3".to_owned());
    let empty = |entity: &str| EventError::EmptyId {
        kind: "slow".to_owned(),
        entity: entity.to_owned(),
    };
    let errors = [
        duplicate.clone(),
        empty("c"),
        empty("d"),
        EventError::EmptyKind("2".to_owned()),
        EventError::EmptyEntity("2".to_owned()),
        EventError::EmptyKind("unknown".to_owned()),
    ];
    let found: Vec<_> = file
        .errors(&errors)
        .iter()
        .map(|error| (error.line(), error.problem().clone()))
        .collect();
    let of = |line: usize, error: &EventError| (line, EventFileProblem::Event(error.clone()));
    let unreadable = file.unreadable()[0].problem().clone();
    assert_eq!(
        found,
        [
            of(2, &errors[4]),
            of(2, &errors[3]),
            of(3, &duplicate),
            (4, unreadable),
            of(5, &duplicate),
            of(6, &errors[1]),
            of(7, &errors[2]),
        ]
    );
    assert_eq!(file.errors(&[]), file.unreadable());
}
