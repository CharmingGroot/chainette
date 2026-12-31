//! Evaluation of correlation rules on datasets with known causes.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use chainette::{Correlator, Event, RuleSet, Timestamp};
use sha2::{Digest, Sha256};

mod application;
mod calls;
mod case;
mod cluster;
mod network;
mod score;

use case::Case;
use score::{
    Score, by_time, first_event, first_events, first_incident, group_of, incidents, largest_change,
    largest_weight, ratio,
};

const USAGE: &str = "\
Usage: chainette-eval <format> --rules <file> [options] <dataset>...

Applies the rules to datasets with known causes and prints the number of correct causes.

Formats:
  network                     Synthetic networks
  cluster                     Recordings of a Kubernetes cluster with one fault
  application                 Recorded metrics and calls of the services of an application
                              with one fault

Options:
  --interval <minutes>        Time between the starts of two faults. The default is the
                              time in the dataset
  --unknown-cables <percent>  Percentage of the cables that the topology does not contain
  --single-path               Use a topology with only one path to each device
  --topology <file>           Topology of the application, required for `application`
  --usual-time <minutes>      Time at the start of a recording that defines the usual values,
                              at least 3. The default is 10
  --max-comparisons <number>  Largest number of comparisons for each rule. The default is the
                              limit of the library

The options `--interval`, `--unknown-cables` and `--single-path` apply only to `network`, and
`--topology` and `--usual-time` apply only to `application`.
";

/// The time without an event after which the baseline `time` starts a new group.
const GAP: i64 = 5 * 60_000;
/// The time after the last event up to which the events are complete.
const AFTER_LAST_EVENT: i64 = 24 * 3_600_000;

enum Format {
    Network(network::Options),
    Cluster,
    Application(application::Options),
}

impl Format {
    fn files(&self, directory: &Path) -> Result<Vec<PathBuf>, String> {
        match self {
            Self::Network(_) => Ok(network::files(directory)),
            Self::Cluster => cluster::files(directory),
            Self::Application(_) => Ok(application::files(directory)),
        }
    }

    /// Returns whether the known causes contain the ids of the events.
    fn has_known_events(&self) -> bool {
        matches!(self, Self::Network(_))
    }

    fn read(&self, directory: &Path) -> Result<Case, String> {
        match self {
            Self::Network(options) => network::read(directory, options),
            Self::Cluster => cluster::read(directory),
            Self::Application(options) => application::read(directory, options),
        }
    }

    fn name(&self, directory: &Path) -> String {
        match self {
            Self::Application(_) => application::name(directory),
            _ => directory
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }
}

struct Arguments {
    format: Format,
    rules: PathBuf,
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
    let mut format = match texts.next().as_deref() {
        Some("network") => Format::Network(network::Options::default()),
        Some("cluster") => Format::Cluster,
        Some("application") => Format::Application(application::Options::default()),
        _ => return Err("the first argument must be the name of a format".to_owned()),
    };
    let mut rules = None;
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
        match (text.as_str(), &mut format) {
            ("--rules", _) => rules = Some(value()?.into()),
            ("--max-comparisons", _) => max_comparisons = Some(number(value()?)?.into()),
            ("--interval", Format::Network(options)) => {
                options.interval = Some(number(value()?)?.into());
            }
            ("--unknown-cables", Format::Network(options)) => {
                options.unknown_cables = number(value()?)?.min(100) as usize;
            }
            ("--single-path", Format::Network(options)) => options.single_path = true,
            ("--topology", Format::Application(options)) => options.topology = value()?.into(),
            ("--usual-time", Format::Application(options)) => {
                options.usual_time = number(value()?)?;
                if options.usual_time < 3 {
                    return Err("`--usual-time` must be at least 3".to_owned());
                }
            }
            _ if text.starts_with('-') => return Err(format!("unknown option `{text}`")),
            _ => datasets.push(text.into()),
        }
    }
    if datasets.is_empty() {
        return Err("a dataset is missing".to_owned());
    }
    if matches!(&format, Format::Application(options) if options.topology.as_os_str().is_empty()) {
        return Err("`--topology` is missing".to_owned());
    }
    Ok(Arguments {
        format,
        rules: rules.ok_or("`--rules` is missing")?,
        max_comparisons,
        datasets,
    })
}

fn evaluate(arguments: &Arguments) -> Result<String, String> {
    let path = arguments.rules.display();
    let text = fs::read_to_string(&arguments.rules).map_err(|error| format!("{path}: {error}"))?;
    let mut lines = format!("rules {}\n", hash([text.as_bytes()]));
    if let Format::Application(options) = &arguments.format {
        let _ = writeln!(
            lines,
            "topology {}",
            hash_of_files(std::slice::from_ref(&options.topology))?
        );
    }
    let has_known_events = arguments.format.has_known_events();
    let mut totals = [(); 3].map(|()| Score::default());
    let mut totals_of_one = [(); 4].map(|()| Score::default());
    let is_application = matches!(arguments.format, Format::Application(_));
    for directory in &arguments.datasets {
        let name = arguments.format.name(directory);
        let case = arguments.format.read(directory)?;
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
        let hash = hash_of_files(&arguments.format.files(directory)?)?;
        let events = case.events.len();
        let explained: Vec<_> = groups
            .iter()
            .filter(|group| !group.is_unexplained)
            .collect();
        let _ = writeln!(
            lines,
            "\ndataset {name}, {events} events, {} incidents, {hash}",
            explained.len()
        );
        lines += &table(&methods, has_known_events);
        if is_application {
            let methods = [
                Score::of_one(&case, first_incident(&groups)),
                Score::of_one(&case, Some(&first_event(&case))),
                Score::of_one(&case, Some(&largest_change(&case, application::EXCESS))),
                Score::of_one(&case, Some(&largest_weight(&case, application::EXCESS))),
            ];
            lines += &table_of_one(&methods);
            let causes = explained
                .iter()
                .flat_map(|group| &group.causes[..group.tied]);
            let causes: BTreeSet<&str> = causes.map(String::as_str).collect();
            let causes = Vec::from_iter(causes).join(", ");
            let _ = writeln!(lines, "  causes of all incidents: {causes}");
            for (total, score) in totals_of_one.iter_mut().zip(&methods) {
                total.add(score);
            }
        }
        if let [fault] = case.faults.as_slice() {
            let selected = group_of(fault, &groups).map(|group| &group.causes[..group.tied]);
            let selected = selected.map_or_else(|| "none".to_owned(), |causes| causes.join(", "));
            let known: Vec<&str> = fault.locations.iter().map(String::as_str).collect();
            let _ = writeln!(lines, "  selected {selected}, correct {}", known.join(", "));
        }
        for (total, score) in totals.iter_mut().zip(&methods) {
            total.add(score);
        }
    }
    if arguments.datasets.len() > 1 {
        lines += "\nall datasets\n";
        lines += &table(&totals, has_known_events);
        if is_application {
            lines += &table_of_one(&totals_of_one);
        }
    }
    lines += "\ncorrect first causes for each kind of fault\n";
    for (kind, hits) in &totals[0].kinds {
        let first = percentage(hits.first, hits.faults);
        let _ = writeln!(lines, "  {kind:<16} {first}, {} tied", hits.tied);
    }
    if is_application {
        lines += "\ncorrect causes of the first incident for each kind of fault\n";
        for (kind, hits) in &totals_of_one[0].kinds {
            let first = percentage(hits.first, hits.faults);
            let event = percentage(totals_of_one[1].kinds[kind].first, hits.faults);
            let _ = writeln!(lines, "  {kind:<16} {first}, first event {event}");
        }
    }
    Ok(lines)
}

fn table(methods: &[Score; 3], has_known_events: bool) -> String {
    let mut lines = String::new();
    let names = ["rules", "first event", "time"];
    for (name, score) in names.iter().zip(methods) {
        let Score {
            all,
            without_events,
            ..
        } = score;
        let pairs = if has_known_events {
            format!(", pairs F1 {:.3}", score.f1())
        } else {
            String::new()
        };
        let _ = writeln!(
            lines,
            "  {name:<12} first {} ({} unexplained), tied {}, first three {}{pairs}, without events {without_events}",
            percentage(all.first, all.faults),
            all.unexplained,
            all.tied,
            percentage(all.first_three, all.faults),
        );
    }
    lines
}

/// Prints the methods that do not use the known time of the fault.
fn table_of_one(methods: &[Score; 4]) -> String {
    let names = [
        "first incident",
        "first of all events",
        "largest change",
        "largest weight",
    ];
    let mut lines = "  without the known time of the fault\n".to_owned();
    for (name, score) in names.iter().zip(methods) {
        let all = score.all;
        let first = percentage(all.first, all.faults);
        let _ = writeln!(lines, "    {name:<20} {first}, tied {}", all.tied);
    }
    lines
}

fn percentage(part: u64, all: u64) -> String {
    format!("{part}/{all} ({:.1}%)", 100.0 * ratio(part, all))
}

fn hash_of_files(paths: &[PathBuf]) -> Result<String, String> {
    let mut files = Vec::new();
    for path in paths {
        let file = fs::read(path);
        files.push(file.map_err(|error| format!("{}: {error}", path.display()))?);
    }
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
