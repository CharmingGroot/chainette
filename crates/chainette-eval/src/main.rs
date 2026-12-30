//! Evaluation of correlation rules on datasets with known causes.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use chainette::{Correlator, Event, RuleSet, Timestamp};
use sha2::{Digest, Sha256};

mod case;
mod network;
mod score;

use score::{Score, by_time, first_events, incidents, ratio};

const USAGE: &str = "\
Usage: chainette-eval network --rules <file> [options] <dataset>...

Applies the rules to datasets with known causes and prints the number of correct causes.

Options:
  --interval <minutes>        Time between the starts of two faults. The default is the
                              time in the dataset
  --unknown-cables <percent>  Percentage of the cables that the topology does not contain
  --single-path               Use a topology with only one path to each device
  --max-comparisons <number>  Largest number of comparisons for each rule. The default is the
                              limit of the library
";

/// The time without an event after which the baseline `time` starts a new group.
const GAP: i64 = 5 * 60_000;
/// The time after the last event up to which the events are complete.
const AFTER_LAST_EVENT: i64 = 24 * 3_600_000;

struct Arguments {
    rules: PathBuf,
    options: network::Options,
    max_comparisons: Option<u64>,
    datasets: Vec<PathBuf>,
}

fn main() -> ExitCode {
    let result = arguments(env::args().skip(1)).and_then(|arguments| evaluate(&arguments));
    match result {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}\n\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn arguments(mut texts: impl Iterator<Item = String>) -> Result<Arguments, String> {
    if texts.next().as_deref() != Some("network") {
        return Err("the first argument must be `network`".to_owned());
    }
    let mut rules = None;
    let mut options = network::Options {
        interval: None,
        unknown_cables: 0,
        single_path: false,
    };
    let mut max_comparisons = None;
    let mut datasets = Vec::new();
    while let Some(text) = texts.next() {
        let mut value = || {
            texts
                .next()
                .ok_or_else(|| format!("`{text}` requires a value"))
        };
        let number = |value: String| {
            value
                .parse::<u32>()
                .map_err(|_| format!("`{value}` is not a number"))
        };
        match text.as_str() {
            "--rules" => rules = Some(value()?.into()),
            "--interval" => options.interval = Some(number(value()?)?.into()),
            "--unknown-cables" => options.unknown_cables = number(value()?)?.min(100) as usize,
            "--max-comparisons" => max_comparisons = Some(number(value()?)?.into()),
            "--single-path" => options.single_path = true,
            _ if text.starts_with('-') => return Err(format!("unknown option `{text}`")),
            _ => datasets.push(text.into()),
        }
    }
    if datasets.is_empty() {
        return Err("a dataset is missing".to_owned());
    }
    Ok(Arguments {
        rules: rules.ok_or("`--rules` is missing")?,
        options,
        max_comparisons,
        datasets,
    })
}

fn evaluate(arguments: &Arguments) -> Result<String, String> {
    let path = arguments.rules.display();
    let text = fs::read_to_string(&arguments.rules).map_err(|error| format!("{path}: {error}"))?;
    let mut lines = format!("rules {}\n", hash([text.as_bytes()]));
    let mut totals = [(); 3].map(|()| Score::default());
    for directory in &arguments.datasets {
        let name = directory.file_name().unwrap_or_default().to_string_lossy();
        let case = network::read(directory, &arguments.options)?;
        let rules = RuleSet::from_yaml(&text).map_err(|errors| format!("{path}: {errors}"))?;
        let kinds = case.events.iter().map(Event::kind);
        let ignored: BTreeSet<&str> = kinds.filter(|kind| rules.is_context(kind)).collect();
        let correlator = Correlator::new(rules, case.topology.clone());
        let mut correlator = correlator.map_err(|errors| format!("{path}: {errors}"))?;
        if let Some(limit) = arguments.max_comparisons {
            correlator = correlator.with_max_comparisons(limit);
        }
        let last = case.events.last().map_or(0, |event| event.at().as_millis());
        let as_of = Timestamp::from_millis(last + AFTER_LAST_EVENT);
        let report = correlator.run(case.events.iter().cloned(), as_of);
        let report = report.map_err(|errors| errors.to_string())?;
        if let Some(skipped) = report.skipped().first() {
            return Err(format!("{name}: {skipped}"));
        }
        let groups = incidents(&case, &report);
        let methods = [
            Score::new(&case, &groups),
            Score::new(&case, &first_events(&case, &groups)),
            Score::new(&case, &by_time(&case, &ignored, GAP)),
        ];
        let hash = dataset_hash(directory)?;
        let events = case.events.len();
        let _ = writeln!(lines, "\ndataset {name}, {events} events, {hash}");
        lines += &table(&methods);
        for (total, score) in totals.iter_mut().zip(&methods) {
            total.add(score);
        }
    }
    if arguments.datasets.len() > 1 {
        lines += "\nall datasets\n";
        lines += &table(&totals);
    }
    lines += "\ncorrect first causes for each kind of fault\n";
    for (kind, hits) in &totals[0].kinds {
        let first = percentage(hits.first, hits.faults);
        let _ = writeln!(lines, "  {kind:<16} {first}, {} tied", hits.tied);
    }
    Ok(lines)
}

fn table(methods: &[Score; 3]) -> String {
    let mut lines = String::new();
    let names = ["rules", "first event", "time"];
    for (name, score) in names.iter().zip(methods) {
        let Score {
            all,
            without_events,
            ..
        } = score;
        let _ = writeln!(
            lines,
            "  {name:<12} first {} ({} unexplained), tied {}, first three {}, pairs F1 {:.3}, without events {without_events}",
            percentage(all.first, all.faults),
            all.unexplained,
            all.tied,
            percentage(all.first_three, all.faults),
            score.f1(),
        );
    }
    lines
}

fn percentage(part: u64, all: u64) -> String {
    format!("{part}/{all} ({:.1}%)", 100.0 * ratio(part, all))
}

fn dataset_hash(directory: &Path) -> Result<String, String> {
    let files = network::FILES.map(|name| fs::read(directory.join(name)));
    let files: Result<Vec<Vec<u8>>, _> = files.into_iter().collect();
    let files = files.map_err(|error| format!("{}: {error}", directory.display()))?;
    Ok(hash(files.iter().map(Vec::as_slice)))
}

/// Returns the first 16 digits of the SHA-256 hash.
fn hash<'a>(texts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for text in texts {
        hash.update(text);
    }
    let digits = hash.finalize();
    digits.iter().take(8).fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}
