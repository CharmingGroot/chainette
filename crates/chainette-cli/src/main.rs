//! The `chainette` command, which applies correlation rules to events.

#![forbid(unsafe_code)]

mod arguments;
mod expected;
mod html;
mod input;
mod output;

use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;
use std::time::SystemTime;

use arguments::{Arguments, Command};
use chainette::{
    Correlator, EventError, ExplainError, Explanation, Report, RuleFile, Skipped, TimeSpan,
    Timestamp,
};
use input::Events;
use serde::Serialize;

/// The accepted difference between the clocks of the event sources and this computer.
const MAX_CLOCK_DIFFERENCE: TimeSpan = TimeSpan::from_mins(5);

const FAILED: u8 = 1;
const USAGE_ERROR: u8 = 2;
const DIFFERENT: u8 = 3;

/// The text for the standard output and the exit status.
type Result = std::result::Result<(String, ExitCode), String>;

fn main() -> ExitCode {
    let arguments = match Arguments::read(std::env::args_os().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            eprintln!("error: {error}\n`chainette --help` lists the commands and options");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let result = match arguments.command {
        Command::Help => Ok((arguments::USAGE.to_owned(), ExitCode::SUCCESS)),
        Command::Version => {
            let version = concat!("chainette ", env!("CARGO_PKG_VERSION"), "\n");
            Ok((version.to_owned(), ExitCode::SUCCESS))
        }
        Command::Check => check(&arguments),
        Command::Run => run(&arguments),
        Command::Test => test(&arguments),
        Command::Explain => explain(&arguments),
    };
    match result {
        Ok((text, code)) => match io::stdout().lock().write_all(text.as_bytes()) {
            Err(error) if error.kind() != ErrorKind::BrokenPipe => {
                eprintln!("error: standard output: {error}");
                ExitCode::from(FAILED)
            }
            _ => code,
        },
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(FAILED)
        }
    }
}

fn check(arguments: &Arguments) -> Result {
    let path = &arguments.rules;
    let files = match arguments.topology.as_deref() {
        None => input::rules(path)?.1,
        topology => input::correlator(path, topology)?.1,
    };
    Ok((output::files_text(path, &files), ExitCode::SUCCESS))
}

fn run(arguments: &Arguments) -> Result {
    let path = arguments.files.first().map_or("-", String::as_str);
    let (correlator, rule_files) = correlator(arguments)?;
    if let Some(html) = &arguments.html {
        let rule_files = rule_files.iter().map(RuleFile::path);
        let others = [
            Some(arguments.rules.as_str()),
            arguments.topology.as_deref(),
        ];
        let inputs = rule_files.chain(others.into_iter().flatten()).chain([path]);
        input::check_output(html, inputs)?;
    }
    let input = events(arguments, path)?;
    let report = report(&correlator, &input, arguments.as_of)?;
    print_excluded(&input, report.invalid_events());
    if let Some(path) = &arguments.html {
        let page = html::page(&html::Input {
            report: &report,
            topology: correlator.topology(),
            events: input.events(),
            excluded: input.excluded(report.invalid_events()),
        });
        std::fs::write(path, page).map_err(|error| format!("{path}: {error}"))?;
    }
    let text = if arguments.json {
        json(&report)?
    } else {
        output::report_text(&report, input.events())
    };
    Ok((text, ExitCode::SUCCESS))
}

fn test(arguments: &Arguments) -> Result {
    let [events, path] = arguments.files.as_slice() else {
        return Err("`test` requires an event file and a file with the expected result".to_owned());
    };
    let mut expected: serde_json::Value = serde_saphyr::from_str(&input::text(path)?)
        .map_err(|error| format!("{path}: {}", error.without_snippet()))?;
    let as_of = expected::as_of(&expected).map_err(|error| format!("{path}: {error}"))?;
    expected::require_no_skipped_rule(&mut expected);
    let (correlator, _) = correlator(arguments)?;
    let input = self::events(arguments, events)?;
    let report = report(&correlator, &input, arguments.as_of.or(as_of))?;
    let found = serde_json::to_value(&report).map_err(|error| error.to_string())?;
    let differences = expected::differences(&expected, &found);
    if differences.is_empty() {
        return Ok((format!("{path}: passed\n"), ExitCode::SUCCESS));
    }
    let text = format!("{path}: failed\n  {}\n", differences.join("\n  "));
    Ok((text, ExitCode::from(DIFFERENT)))
}

fn explain(arguments: &Arguments) -> Result {
    let [path, ids @ ..] = arguments.files.as_slice() else {
        return Err("`explain` requires an event file".to_owned());
    };
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (correlator, _) = correlator(arguments)?;
    let input = events(arguments, path)?;
    let as_of = as_of(arguments.as_of, &input)?;
    let explainer = correlator
        .explainer(input.events().iter().cloned(), as_of)
        .map_err(|errors| input.errors(errors.as_slice()))?;
    print_excluded(&input, explainer.invalid_events());
    let explain = |rule: &str| match &arguments.silent {
        Some(entity) => explainer.explain_silent(rule, entity, &ids),
        None => explainer.explain(rule, &ids),
    };
    let mut skipped = Vec::new();
    let explanations = if let Some(id) = &arguments.result {
        vec![
            explainer
                .explain_result(id)
                .map_err(|error| error.to_string())?,
        ]
    } else if let Some(rule) = &arguments.rule {
        vec![explain(rule).map_err(|error| error.to_string())?]
    } else {
        let mut explanations = Vec::new();
        for rule in correlator.rules().rules() {
            if arguments.silent.is_some() && !rule.accepts_silent_cause() {
                continue;
            }
            match explain(rule.id()) {
                Ok(explanation) if explanation.selects_events() => explanations.push(explanation),
                Ok(_) => {}
                Err(ExplainError::Skipped(rule)) => skipped.push(rule),
                Err(error) => return Err(error.to_string()),
            }
        }
        explanations
    };
    if arguments.json {
        let explained = Explained {
            as_of: as_of.to_string(),
            explanations,
            skipped,
        };
        return Ok((json(&explained)?, ExitCode::SUCCESS));
    }
    let can_be_silent = |explanation: &Explanation| {
        let mut rules = correlator.rules().rules().iter();
        !explanation.is_match()
            && arguments.silent.is_none()
            && rules.any(|rule| rule.id() == explanation.rule() && rule.accepts_silent_cause())
    };
    let texts = explanations
        .iter()
        .map(|explanation| output::explanation_text(explanation, can_be_silent(explanation)));
    let mut text: String = texts.collect();
    if text.is_empty() {
        text.push_str("no rule selects all given events\n");
    }
    for rule in skipped {
        text.push_str(&format!("skipped: {rule}\n"));
    }
    Ok((text, ExitCode::SUCCESS))
}

/// The output of `explain --json`.
#[derive(Serialize)]
struct Explained {
    as_of: String,
    explanations: Vec<Explanation>,
    skipped: Vec<Skipped>,
}

fn json(value: &impl Serialize) -> std::result::Result<String, String> {
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    Ok(text + "\n")
}

fn report(
    correlator: &Correlator,
    input: &Events,
    as_of: Option<Timestamp>,
) -> std::result::Result<Report, String> {
    let as_of = self::as_of(as_of, input)?;
    let report = correlator
        .run(input.events().iter().cloned(), as_of)
        .map_err(|errors| input.errors(errors.as_slice()))?;
    Ok(report.with_impacts(correlator.topology()))
}

fn events(arguments: &Arguments, path: &str) -> std::result::Result<Events, String> {
    let events = Events::read(path)?;
    if !arguments.skip_invalid {
        events.require_readable()?;
    }
    Ok(events)
}

/// Prints the excluded lines and events to the standard error.
fn print_excluded(input: &Events, errors: &[EventError]) {
    let errors = input.errors(errors);
    if !errors.is_empty() {
        eprintln!("excluded:\n{errors}");
    }
}

fn correlator(arguments: &Arguments) -> std::result::Result<(Correlator, Vec<RuleFile>), String> {
    let (correlator, files) = input::correlator(&arguments.rules, arguments.topology.as_deref())?;
    let correlator = match arguments.max_comparisons {
        Some(comparisons) => correlator.with_max_comparisons(comparisons),
        None => correlator,
    };
    let correlator = if arguments.skip_invalid {
        correlator.skip_invalid_events()
    } else {
        correlator
    };
    Ok((correlator, files))
}

/// Returns the given time, or the time of the latest event. An event in the future is an
/// error in this case, because it would confirm the absence of events that can still occur.
fn as_of(given: Option<Timestamp>, input: &Events) -> std::result::Result<Timestamp, String> {
    if let Some(as_of) = given {
        return Ok(as_of);
    }
    let Some((position, latest)) = input.latest() else {
        return Ok(Timestamp::from_millis(0));
    };
    if latest.at() > Timestamp::from(SystemTime::now()) + MAX_CLOCK_DIFFERENCE {
        return Err(output::printable(&format!(
            "{position}: event `{}` has the time {}, which is in the future. Correct the event, \
             or set `--as-of` to the time up to which the events are complete",
            latest.id(),
            latest.at()
        )));
    }
    Ok(latest.at())
}
