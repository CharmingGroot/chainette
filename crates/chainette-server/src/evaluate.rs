use std::borrow::Cow;
use std::collections::BTreeSet;
use std::time::SystemTime;

use chainette::{
    Correlator, Diff, EventError, EventFile, EventFileError, ExplainError, FileError, FileProblem,
    ReportFile, Timestamp,
};
use chainette_cli::evaluation::{self, Question};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};

use crate::parameters::Parameters;
use crate::rule_sets::RuleSet;

/// The maximum number of errors in a response.
const MAX_ERRORS: usize = 100;

/// The status, the JSON text and the headers of a response.
pub struct Answer {
    pub status: StatusCode,
    pub body: String,
    pub digest: Option<String>,
    pub skipped_rules: Option<usize>,
    pub excluded_lines: Option<usize>,
}

#[derive(Serialize)]
struct Errors<'a> {
    errors: &'a [Problem],
}

#[derive(Serialize)]
struct Problem {
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<String>,
    message: String,
}

/// The body of a request for the differences.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reports {
    previous: ReportFile,
    current: ReportFile,
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self {
            line: None,
            rule: None,
            message,
        }
    }
}

impl From<&EventFileError> for Problem {
    fn from(error: &EventFileError) -> Self {
        Self {
            line: u64::try_from(error.line()).ok(),
            ..Self::from(error.problem().to_string())
        }
    }
}

impl From<&FileError> for Problem {
    fn from(error: &FileError) -> Self {
        let rule = match error.problem() {
            FileProblem::Rule(error) => error.rule(),
            FileProblem::BothKeys { rule, .. }
            | FileProblem::NoOutcome(rule)
            | FileProblem::RelationForm(rule)
            | FileProblem::SpanWithoutCount { rule, .. } => Some(rule.as_str()),
            _ => None,
        };
        Self {
            line: error.line(),
            rule: rule.map(str::to_owned),
            message: error.problem().to_string(),
        }
    }
}

impl Answer {
    fn json(status: StatusCode, value: &impl Serialize) -> Self {
        let (status, body) = match evaluation::json(value) {
            Ok(body) => (status, body),
            Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
        };
        Self {
            status,
            body,
            digest: None,
            skipped_rules: None,
            excluded_lines: None,
        }
    }

    pub fn error(status: StatusCode, message: impl Into<String>) -> Self {
        Self::errors(status, [Problem::from(message.into())])
    }

    fn errors(status: StatusCode, problems: impl IntoIterator<Item = impl Into<Problem>>) -> Self {
        let mut problems: Vec<Problem> = problems.into_iter().map(Into::into).collect();
        if problems.len() > MAX_ERRORS {
            let further = problems.len() - MAX_ERRORS;
            problems.truncate(MAX_ERRORS);
            problems.push(Problem::from(format!("{further} further errors")));
        }
        Self::json(status, &Errors { errors: &problems })
    }
}

/// Applies the rules to the events of a request.
pub fn run(rule_set: &RuleSet, parameters: &Parameters, body: &[u8]) -> Answer {
    evaluate(rule_set, parameters, body, |correlator, file, as_of| {
        let report = correlator
            .run(file.events().iter().cloned(), as_of)
            .map_err(|errors| event_errors(file, errors.as_slice()))?
            .with_impacts(correlator.topology());
        Ok(Answer {
            skipped_rules: Some(report.skipped().len()),
            excluded_lines: Some(excluded(file, report.invalid_events())),
            ..Answer::json(StatusCode::OK, &report)
        })
    })
}

/// Explains the results for the events of a request.
pub fn explain(rule_set: &RuleSet, parameters: &Parameters, body: &[u8]) -> Answer {
    evaluate(rule_set, parameters, body, |correlator, file, as_of| {
        let explainer = correlator
            .explainer(file.events().iter().cloned(), as_of)
            .map_err(|errors| event_errors(file, errors.as_slice()))?;
        let question = Question {
            events: parameters.events.iter().map(String::as_str).collect(),
            rule: parameters.rule.as_deref(),
            silent: parameters.silent.as_deref(),
            result: parameters.result.as_deref(),
        };
        let explained =
            evaluation::explain(correlator, &explainer, as_of, &question).map_err(|error| {
                let status = match error {
                    ExplainError::UnknownRule(_)
                    | ExplainError::UnknownEvent(_)
                    | ExplainError::UnknownResult(_) => StatusCode::NOT_FOUND,
                    _ => StatusCode::BAD_REQUEST,
                };
                Answer::error(status, error.to_string())
            })?;
        Ok(Answer {
            skipped_rules: Some(explained.skipped.len()),
            excluded_lines: Some(excluded(file, explainer.invalid_events())),
            ..Answer::json(StatusCode::OK, &explained)
        })
    })
}

/// Validates a rule file.
pub fn check(body: &[u8]) -> Answer {
    let Ok(text) = std::str::from_utf8(body) else {
        return Answer::error(StatusCode::BAD_REQUEST, "the text is not UTF-8");
    };
    match chainette::RuleSet::from_yaml(text) {
        Ok(_) => Answer::json(StatusCode::OK, &Errors { errors: &[] }),
        Err(errors) => Answer::errors(StatusCode::BAD_REQUEST, errors.as_slice()),
    }
}

/// Returns the differences between the two reports of a request.
pub fn diff(body: &[u8]) -> Answer {
    let reports: Reports = match serde_json::from_slice(body) {
        Ok(reports) => reports,
        Err(error) => return Answer::error(StatusCode::BAD_REQUEST, error.to_string()),
    };
    match Diff::new(&reports.previous, &reports.current) {
        Ok(diff) => Answer::json(StatusCode::OK, &diff),
        Err(error) => Answer::error(StatusCode::BAD_REQUEST, error.to_string()),
    }
}

fn evaluate(
    rule_set: &RuleSet,
    parameters: &Parameters,
    body: &[u8],
    evaluate: impl FnOnce(&Correlator, &EventFile, Timestamp) -> Result<Answer, Answer>,
) -> Answer {
    let mut correlator = Cow::Borrowed(&rule_set.correlator);
    if let Some(comparisons) = parameters.max_comparisons {
        correlator = Cow::Owned(correlator.into_owned().with_max_comparisons(comparisons));
    }
    if parameters.skip_invalid {
        correlator = Cow::Owned(correlator.into_owned().skip_invalid_events());
    }
    let file = EventFile::from_json(body);
    let result = if !parameters.skip_invalid && !file.unreadable().is_empty() {
        Err(event_errors(&file, &[]))
    } else {
        as_of(parameters, &file).and_then(|as_of| evaluate(&correlator, &file, as_of))
    };
    let mut answer = result.unwrap_or_else(|error| error);
    answer.digest = Some(rule_set.digest.clone());
    answer
}

fn as_of(parameters: &Parameters, file: &EventFile) -> Result<Timestamp, Answer> {
    if let Some(as_of) = parameters.as_of {
        return Ok(as_of);
    }
    evaluation::latest_time(file, SystemTime::now()).map_err(|event| {
        let message = format!(
            "{event}. Correct the event, or set `as_of` to the time up to which the events are \
             complete"
        );
        let problem = Problem {
            line: u64::try_from(event.line).ok(),
            ..Problem::from(message)
        };
        Answer::errors(StatusCode::BAD_REQUEST, [problem])
    })
}

fn event_errors(file: &EventFile, errors: &[EventError]) -> Answer {
    Answer::errors(StatusCode::BAD_REQUEST, &file.errors(errors))
}

/// Returns the number of lines that `skip_invalid` excluded.
fn excluded(file: &EventFile, errors: &[EventError]) -> usize {
    let lines = file.errors(errors);
    let lines: BTreeSet<usize> = lines.iter().map(EventFileError::line).collect();
    lines.len()
}
