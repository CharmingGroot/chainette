//! Results with the content of `run --json` and `explain --json`.

use std::cmp::Reverse;
use std::fmt;
use std::time::SystemTime;

use chainette::{
    Correlator, Disabled, EventFile, ExplainError, Explainer, Explanation, Skipped, TimeSpan,
    Timestamp,
};
use serde::Serialize;

/// The accepted difference between the clocks of the event sources and this computer.
const MAX_CLOCK_DIFFERENCE: TimeSpan = TimeSpan::from_mins(5);

/// An event has a time in the future.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FutureEvent {
    /// The line of the event.
    pub line: usize,
    /// The id of the event.
    pub id: String,
    /// The time of the event.
    pub at: Timestamp,
}

impl fmt::Display for FutureEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "event `{}` has the time {}, which is in the future",
            self.id, self.at
        )
    }
}

/// Returns the time of the latest event. An event in the future is an error, because it would
/// confirm the absence of events that can still occur.
pub fn latest_time(file: &EventFile, now: SystemTime) -> Result<Timestamp, FutureEvent> {
    let latest = file
        .iter()
        .max_by_key(|(line, event)| (event.at(), Reverse(*line)));
    let Some((line, event)) = latest else {
        return Ok(Timestamp::from_millis(0));
    };
    if event.at() > Timestamp::from(now) + MAX_CLOCK_DIFFERENCE {
        return Err(FutureEvent {
            line,
            id: event.id().to_owned(),
            at: event.at(),
        });
    }
    Ok(event.at())
}

/// Selects the explanations. A result cannot be combined with the other fields.
#[derive(Debug, Clone, Default)]
pub struct Question<'a> {
    /// The ids of the events that a match has to contain.
    pub events: Vec<&'a str>,
    /// The rule. Without a rule, all rules that select the given events are explained.
    pub rule: Option<&'a str>,
    /// The entity of a cause without an event.
    pub silent: Option<&'a str>,
    /// The id of a created or provisional result.
    pub result: Option<&'a str>,
}

/// The output of `explain --json`.
#[derive(Debug, Serialize)]
pub struct Explained {
    as_of: String,
    /// The explanations in the order of the rules.
    pub explanations: Vec<Explanation>,
    /// The rules that were skipped.
    pub skipped: Vec<Skipped>,
    /// The disabled rules, which have no explanation.
    pub disabled: Vec<Disabled>,
}

/// Returns the explanations that `question` selects.
pub fn explain(
    correlator: &Correlator,
    explainer: &Explainer<'_>,
    as_of: Timestamp,
    question: &Question<'_>,
) -> Result<Explained, ExplainError> {
    let explain = |rule: &str| match question.silent {
        Some(entity) => explainer.explain_silent(rule, entity, &question.events),
        None => explainer.explain(rule, &question.events),
    };
    let mut skipped = Vec::new();
    let mut disabled = Vec::new();
    let explanations = if let Some(id) = question.result {
        vec![explainer.explain_result(id)?]
    } else if let Some(rule) = question.rule {
        vec![explain(rule)?]
    } else {
        disabled.extend_from_slice(explainer.disabled());
        let mut explanations = Vec::new();
        for rule in correlator.rules().rules() {
            if question.silent.is_some() && !rule.accepts_silent_cause() {
                continue;
            }
            match explain(rule.id()) {
                Ok(explanation) if explanation.selects_events() => explanations.push(explanation),
                Ok(_) => {}
                Err(ExplainError::Skipped(rule)) => skipped.push(rule),
                Err(error) => return Err(error),
            }
        }
        explanations
    };
    Ok(Explained {
        as_of: as_of.to_string(),
        explanations,
        skipped,
        disabled,
    })
}

/// Returns the JSON text of a report or of explanations.
pub fn json(value: &impl Serialize) -> Result<String, serde_json::Error> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}
