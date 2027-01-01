//! The `chainette` command, which applies correlation rules to events.

#![forbid(unsafe_code)]

mod arguments;
mod expected;
mod html;
mod input;
mod output;

use std::io::{self, ErrorKind, Write};
use std::num::NonZeroUsize;
use std::process::ExitCode;
use std::thread::available_parallelism;

use arguments::{Arguments, Command};
use chainette::{
    Correlator, Diff, EventError, Explanation, Report, ReportFile, RuleFile, Skipped, Timestamp,
};
use chainette_cli::evaluation::{self, Question};
use chainette_cli::files;
use input::Events;
use serde::Serialize;

const FAILED: u8 = 1;
const USAGE_ERROR: u8 = 2;
const DIFFERENT: u8 = 3;
const SKIPPED: u8 = 4;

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
        Command::Diff => diff(&arguments),
        Command::Impact => impact(&arguments),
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
    let paths = &arguments.paths;
    let (rules, files) = if paths.topology.is_some() {
        let loaded = files::load(paths)?;
        (loaded.correlator.rules().clone(), loaded.files)
    } else {
        let read = files::rules(paths)?;
        (read.rules, read.files)
    };
    let text = output::files_text(&paths.rules, &files, rules.settings());
    Ok((text, ExitCode::SUCCESS))
}

fn run(arguments: &Arguments) -> Result {
    let path = arguments.files.first().map_or("-", String::as_str);
    let (correlator, rule_files) = correlator(arguments)?;
    if let Some(html) = &arguments.html {
        let rule_files = rule_files.iter().map(RuleFile::path);
        let paths = &arguments.paths;
        let others = [
            Some(paths.rules.as_str()),
            paths.topology.as_deref(),
            paths.settings.as_deref(),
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
    Ok((text, completed(arguments, report.skipped())))
}

fn test(arguments: &Arguments) -> Result {
    let [events, path] = arguments.files.as_slice() else {
        return Err("`test` requires an event file and a file with the expected result".to_owned());
    };
    let mut expected: serde_json::Value = serde_saphyr::from_str(&files::text(path)?)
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
    let question = Question {
        events: ids,
        rule: arguments.rule.as_deref(),
        silent: arguments.silent.as_deref(),
        result: arguments.result.as_deref(),
    };
    let explained = evaluation::explain(&correlator, &explainer, as_of, &question)
        .map_err(|error| error.to_string())?;
    let code = completed(arguments, &explained.skipped);
    if arguments.json {
        return Ok((json(&explained)?, code));
    }
    let can_be_silent = |explanation: &Explanation| {
        let mut rules = correlator.rules().rules().iter();
        !explanation.is_match()
            && arguments.silent.is_none()
            && rules.any(|rule| rule.id() == explanation.rule() && rule.accepts_silent_cause())
    };
    let texts = explained
        .explanations
        .iter()
        .map(|explanation| output::explanation_text(explanation, can_be_silent(explanation)));
    let texts: String = texts.collect();
    let skipped = explained.skipped.iter();
    let mut text: String = skipped.map(|rule| format!("skipped: {rule}\n")).collect();
    if texts.is_empty() {
        text.push_str("no rule selects all given events\n");
    }
    text.push_str(&texts);
    for disabled in &explained.disabled {
        text += &(files::printable(&output::disabled_text(disabled)) + "\n");
    }
    Ok((text, code))
}

/// Returns the exit status of a completed evaluation.
fn completed(arguments: &Arguments, skipped: &[Skipped]) -> ExitCode {
    if arguments.fail_on_skipped_rules && !skipped.is_empty() {
        ExitCode::from(SKIPPED)
    } else {
        ExitCode::SUCCESS
    }
}

fn diff(arguments: &Arguments) -> Result {
    let [previous, current] = arguments.files.as_slice() else {
        return Err("`diff` requires a previous and a current report".to_owned());
    };
    let read = |path: &String| -> std::result::Result<ReportFile, String> {
        serde_json::from_str(&files::text(path)?).map_err(|error| format!("{path}: {error}"))
    };
    let diff = Diff::new(&read(previous)?, &read(current)?).map_err(|error| error.to_string())?;
    let text = if arguments.json {
        json(&diff)?
    } else {
        output::diff_text(&diff)
    };
    Ok((text, ExitCode::SUCCESS))
}

fn impact(arguments: &Arguments) -> Result {
    let path = arguments.paths.topology.as_deref().unwrap_or_default();
    let (topology, _) = files::topology(path)?;
    let mut errors = Vec::new();
    if !topology.defines_impact() {
        errors.push("the topology contains neither `dependent` nor a path from an origin".into());
    }
    let mut impacts = Vec::new();
    for entity in &arguments.files {
        match topology.impact_of(entity) {
            Some(impact) => impacts.push((entity.as_str(), impact)),
            None => errors.push(format!(
                "the topology does not contain the entity `{entity}`"
            )),
        }
    }
    if !errors.is_empty() {
        let lines = errors.iter();
        let lines = lines.map(|error| format!("{path}: {}", files::printable(error)));
        return Err(lines.collect::<Vec<_>>().join("\n"));
    }
    let text = if arguments.json {
        json(&output::Impacts::new(&impacts))?
    } else {
        output::impacts_text(&impacts)
    };
    Ok((text, ExitCode::SUCCESS))
}

fn json(value: &impl Serialize) -> std::result::Result<String, String> {
    evaluation::json(value).map_err(|error| error.to_string())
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
    let loaded = files::load(&arguments.paths)?;
    let (correlator, files) = (loaded.correlator, loaded.files);
    let correlator = match arguments.max_comparisons {
        Some(comparisons) => correlator.with_max_comparisons(comparisons),
        None => correlator,
    };
    let threads = arguments.threads.or_else(|| available_parallelism().ok());
    let correlator = correlator.with_threads(threads.map_or(1, NonZeroUsize::get));
    let correlator = if arguments.skip_invalid {
        correlator.skip_invalid_events()
    } else {
        correlator
    };
    Ok((correlator, files))
}

/// Returns the given time, or the time of the latest event.
fn as_of(given: Option<Timestamp>, input: &Events) -> std::result::Result<Timestamp, String> {
    given.map_or_else(|| input.latest_time(), Ok)
}
