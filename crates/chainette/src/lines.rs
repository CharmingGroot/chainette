use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use serde::Deserialize;

use crate::event::{Event, EventError, Number, Timestamp, TimestampError, Value};

/// Events in JSON Lines format with their line numbers, which start at 1.
///
/// Each line contains one event as a JSON object. The [reference] describes the keys. A line
/// that contains no event does not affect the other lines and is listed in
/// [`EventLines::unreadable`]. Empty lines are skipped.
///
/// ```
/// use chainette::EventLines;
///
/// let text = r#"{"id": "1", "at": "2026-01-05T10:00:00Z", "kind": "down", "entity": "db"}
/// {"id": "2", "at": "10:01", "kind": "slow", "entity": "web"}"#;
/// let lines = EventLines::from_json(text.as_bytes());
/// assert_eq!(lines.events().len(), 1);
/// assert_eq!(
///     lines.unreadable()[0].to_string(),
///     "line 2: `at` is `10:01`: expected a time with an offset, such as 2026-01-05T10:00:00Z"
/// );
/// ```
///
/// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#events
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventLines {
    events: Vec<Event>,
    /// The line of each event.
    numbers: Vec<usize>,
    unreadable: Vec<LineError>,
}

impl EventLines {
    /// Reads all lines of a text in UTF-8. A byte order mark at the beginning is ignored.
    pub fn from_json(text: &[u8]) -> Self {
        let mut lines = Self::default();
        let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
        for (line, text) in (1..).zip(text.split(|&byte| byte == b'\n')) {
            match event(text) {
                Ok(Some(event)) => {
                    lines.events.push(event);
                    lines.numbers.push(line);
                }
                Ok(None) => {}
                Err(problem) => lines.unreadable.push(LineError { line, problem }),
            }
        }
        lines
    }

    /// Returns the events in the order of the lines.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Returns the line number of each event with the event.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &Event)> {
        self.numbers.iter().copied().zip(&self.events)
    }

    /// Returns one error for each line that contains no event.
    pub fn unreadable(&self) -> &[LineError] {
        &self.unreadable
    }

    /// Returns the errors of the unreadable lines and the given errors of the events in the
    /// order of the lines. An error that refers to several lines, such as
    /// [`EventError::DuplicateId`], is returned for each of these lines.
    ///
    /// The errors of the events are returned by [`Correlator::run`](crate::Correlator::run) or
    /// [`Report::invalid_events`](crate::Report::invalid_events).
    pub fn errors(&self, errors: &[EventError]) -> Vec<LineError> {
        let mut by_id: BTreeMap<&str, Vec<&EventError>> = BTreeMap::new();
        let mut without_id = BTreeMap::new();
        for error in errors {
            match error {
                EventError::EmptyId { kind, entity } => {
                    without_id.insert((kind.as_str(), entity.as_str()), error);
                }
                _ => {
                    let id = error.id().unwrap_or_default();
                    by_id.entry(id).or_default().push(error);
                }
            }
        }
        let mut lines = self.unreadable.clone();
        for (line, event) in self.iter() {
            let found = if event.id().trim().is_empty() {
                let error = without_id.get(&(event.kind(), event.entity()));
                error.map(std::slice::from_ref)
            } else {
                by_id.get(event.id()).map(Vec::as_slice)
            };
            lines.extend(found.unwrap_or_default().iter().map(|&error| LineError {
                line,
                problem: LineProblem::Event(error.clone()),
            }));
        }
        lines.sort_by_cached_key(|error| (error.line, error.problem.to_string()));
        lines
    }
}

/// An error in a line with an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineError {
    line: usize,
    problem: LineProblem,
}

impl LineError {
    /// Returns the line number, starting at 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// Returns the problem.
    pub fn problem(&self) -> &LineProblem {
        &self.problem
    }
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.problem)
    }
}

impl Error for LineError {}

/// The problem described by a [`LineError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineProblem {
    /// The line is not UTF-8.
    NotUtf8,
    /// The line is not a JSON object, or contains an unknown key, a missing key or a value of
    /// an invalid type.
    Json {
        /// The column, starting at 1.
        column: usize,
        /// The description of the error.
        message: String,
    },
    /// The key `at` contains this text, which is not a time with an offset.
    Time(String),
    /// The value with this name is neither a text nor a number.
    ValueType(String),
    /// The value with this name is a number outside the range of [`Number`].
    ValueRange(String),
    /// The line contains an invalid event.
    Event(EventError),
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUtf8 => f.write_str("the line is not UTF-8"),
            Self::Json { column, message } => write!(f, "column {column}: {message}"),
            Self::Time(text) => {
                write!(f, "`at` is `{text}`: {}", TimestampError)
            }
            Self::ValueType(name) => {
                write!(f, "the value `{name}` is not a text or a number")
            }
            Self::ValueRange(name) => {
                write!(f, "the value `{name}` is outside the range of numbers")
            }
            Self::Event(error) => error.fmt(f),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventEntry {
    id: String,
    at: String,
    kind: String,
    entity: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    values: BTreeMap<String, serde_json::Value>,
    source: Option<String>,
}

/// Returns the event of a line, or `None` if the line is empty.
fn event(line: &[u8]) -> Result<Option<Event>, LineProblem> {
    let line = std::str::from_utf8(line).map_err(|_| LineProblem::NotUtf8)?;
    if line.trim().is_empty() {
        return Ok(None);
    }
    let entry: EventEntry = serde_json::from_str(line).map_err(|error| {
        let message = error.to_string();
        let position = format!(" at line {} column {}", error.line(), error.column());
        let message = message.strip_suffix(&position).unwrap_or(&message);
        LineProblem::Json {
            column: error.column(),
            message: message.to_owned(),
        }
    })?;
    let Ok(at) = entry.at.parse::<Timestamp>() else {
        return Err(LineProblem::Time(entry.at));
    };
    let mut event = Event::new(entry.id, entry.kind, entry.entity, at);
    for tag in entry.tags {
        event = event.with_tag(tag);
    }
    for (name, value) in entry.values {
        let value: Value = match value {
            serde_json::Value::String(text) => text.into(),
            serde_json::Value::Number(number) => match number.as_f64().and_then(Number::new) {
                Some(number) => number.into(),
                None => return Err(LineProblem::ValueRange(name)),
            },
            _ => return Err(LineProblem::ValueType(name)),
        };
        event = event.with_value(name, value);
    }
    Ok(Some(match entry.source {
        Some(source) => event.with_source(source),
        None => event,
    }))
}
