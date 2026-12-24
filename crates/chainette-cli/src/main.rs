//! The `chainette` command, which applies correlation rules to events.

#![forbid(unsafe_code)]

mod arguments;
mod expected;
mod input;
mod output;

use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;

use arguments::{Arguments, Command};
use chainette::{Event, Explanation, Report, Rule, Timestamp};
use output::ReportEntry;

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
    let count = match arguments.topology.as_deref() {
        None => input::rules(&arguments.rules)?.rules().len(),
        topology => {
            let correlator = input::correlator(&arguments.rules, topology)?;
            correlator.rules().rules().len()
        }
    };
    let text = format!("{}: {count} rules\n", arguments.rules);
    Ok((text, ExitCode::SUCCESS))
}

fn run(arguments: &Arguments) -> Result {
    let path = arguments.files.first().map_or("-", String::as_str);
    let (report, events, as_of) = report(arguments, path, arguments.as_of)?;
    let text = if arguments.json {
        json(&ReportEntry::new(&report, as_of))? + "\n"
    } else {
        output::report_text(&report, &events)
    };
    Ok((text, ExitCode::SUCCESS))
}

fn test(arguments: &Arguments) -> Result {
    let [events, path] = arguments.files.as_slice() else {
        return Err("`test` requires an event file and a file with the expected result".to_owned());
    };
    let expected: serde_json::Value = serde_saphyr::from_str(&input::text(path)?)
        .map_err(|error| format!("{path}: {}", error.without_snippet()))?;
    let as_of = expected::as_of(&expected).map_err(|error| format!("{path}: {error}"))?;
    let (report, _, as_of) = report(arguments, events, arguments.as_of.or(as_of))?;
    let found = serde_json::to_value(ReportEntry::new(&report, as_of))
        .map_err(|error| error.to_string())?;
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
    let correlator = input::correlator(&arguments.rules, arguments.topology.as_deref())?;
    let events = input::events(path)?;
    let as_of = arguments.as_of.unwrap_or_else(|| last(&events));
    let explainer = correlator
        .explainer(events, as_of)
        .map_err(|errors| input::located(path, &errors))?;
    let explain = |rule: &str| {
        match &arguments.silent {
            Some(entity) => explainer.explain_silent(rule, entity, &ids),
            None => explainer.explain(rule, &ids),
        }
        .map_err(|error| error.to_string())
    };
    let text = |rule: &Rule, explanation: &Explanation| {
        let can_be_silent = rule.accepts_silent_cause() && arguments.silent.is_none();
        output::explanation_text(explanation, can_be_silent && !explanation.is_match())
    };
    let mut texts = Vec::new();
    if let Some(rule) = &arguments.rule {
        let explanation = explain(rule)?;
        let mut rules = correlator.rules().rules().iter();
        let rule = rules.find(|known| known.id() == rule);
        texts.extend(rule.map(|rule| text(rule, &explanation)));
        return Ok((texts.concat(), ExitCode::SUCCESS));
    }
    for rule in correlator.rules().rules() {
        if arguments.silent.is_some() && !rule.accepts_silent_cause() {
            continue;
        }
        let explanation = explain(rule.id())?;
        if explanation.selects_events() {
            texts.push(text(rule, &explanation));
        }
    }
    if texts.is_empty() {
        texts.push("no rule selects all given events\n".to_owned());
    }
    Ok((texts.concat(), ExitCode::SUCCESS))
}

fn report(
    arguments: &Arguments,
    path: &str,
    as_of: Option<Timestamp>,
) -> std::result::Result<(Report, Vec<Event>, Timestamp), String> {
    let correlator = input::correlator(&arguments.rules, arguments.topology.as_deref())?;
    let events = input::events(path)?;
    let as_of = as_of.unwrap_or_else(|| last(&events));
    let report = correlator
        .run(events.iter().cloned(), as_of)
        .map_err(|errors| input::located(path, &errors))?;
    Ok((report, events, as_of))
}

/// Returns the time of the latest event.
fn last(events: &[Event]) -> Timestamp {
    let times = events.iter().map(Event::at);
    times.max().unwrap_or(Timestamp::from_millis(0))
}

fn json(value: &impl serde::Serialize) -> std::result::Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|error| error.to_string())
}
