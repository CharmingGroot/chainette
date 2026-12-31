//! Evaluation of correlation rules on datasets with known causes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use chainette::{Correlator, Event, Report, RuleSet, Timestamp, Value};
use sha2::{Digest, Sha256};

mod application;
mod calls;
mod case;
mod cluster;
mod network;
mod score;

use case::Case;
use score::{
    Hits, Score, by_time, earliest, first_event, first_events, first_incident, first_result,
    group_of, incidents, largest_change, largest_weight, most_events, ratio,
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
  --known-incidents           Apply the rules to the alarms of each incident in the dataset
                              separately. It cannot be combined with `--interval`
  --topology <file>           Topology of the application, required for `application`
  --usual-time <minutes>      Time at the start of a recording that defines the usual values,
                              at least 3. The default is 10
  --max-comparisons <number>  Largest number of comparisons for each rule. The default is the
                              limit of the library

The options `--interval`, `--unknown-cables`, `--single-path` and `--known-incidents` apply only
to `network`, and `--topology` and `--usual-time` apply only to `application`.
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
            ("--known-incidents", Format::Network(options)) => options.known_incidents = true,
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
    if matches!(&format, Format::Network(options) if options.known_incidents && options.interval.is_some())
    {
        return Err("`--known-incidents` cannot be combined with `--interval`".to_owned());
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
    if matches!(&arguments.format, Format::Network(options) if options.known_incidents) {
        return Ok(lines + &evaluate_known_incidents(arguments, &text)?);
    }
    let has_known_events = arguments.format.has_known_events();
    let mut totals = [(); 3].map(|()| Score::default());
    let mut totals_of_one = [(); 4].map(|()| Score::default());
    let is_application = matches!(arguments.format, Format::Application(_));
    for directory in &arguments.datasets {
        let name = arguments.format.name(directory);
        let case = arguments.format.read(directory)?;
        let correlator = correlator(arguments, &text, &case)?;
        let rules = correlator.rules();
        let kinds = case.events.iter().map(Event::kind);
        let ignored: BTreeSet<&str> = kinds.filter(|kind| rules.is_context(kind)).collect();
        let report = run(&correlator, &case).map_err(|error| format!("{name}: {error}"))?;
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

fn correlator(arguments: &Arguments, text: &str, case: &Case) -> Result<Correlator, String> {
    let path = arguments.rules.display();
    let rules = RuleSet::from_yaml(text).map_err(|errors| format!("{path}: {errors}"))?;
    let correlator = Correlator::new(rules, case.topology.clone());
    let correlator = correlator.map_err(|errors| format!("{path}: {errors}"))?;
    Ok(match arguments.max_comparisons {
        Some(limit) => correlator.with_max_comparisons(limit),
        None => correlator,
    })
}

fn run(correlator: &Correlator, case: &Case) -> Result<Report, String> {
    let last = case.events.last().map_or(0, |event| event.at().as_millis());
    let as_of = Timestamp::from_millis(last + AFTER_LAST_EVENT);
    let report = correlator.run(case.events.iter().cloned(), as_of);
    let report = report.map_err(|errors| errors.to_string())?;
    match report.skipped().first() {
        Some(skipped) => Err(skipped.to_string()),
        None => Ok(report),
    }
}

/// Applies the rules to the events of each fault separately.
fn evaluate_known_incidents(arguments: &Arguments, text: &str) -> Result<String, String> {
    let mut lines = String::new();
    let mut results = Vec::new();
    for directory in &arguments.datasets {
        let name = arguments.format.name(directory);
        let mut case = arguments.format.read(directory)?;
        let correlator = correlator(arguments, text, &case)?;
        let all = std::mem::take(&mut case.events);
        let positions: BTreeMap<&str, usize> = all.iter().map(Event::id).zip(0..).collect();
        for fault in std::mem::take(&mut case.faults) {
            let given = fault.events.iter().map(|id| positions[id.as_str()]);
            let given: Vec<usize> = given.collect();
            let sorted: BTreeSet<usize> = given.iter().copied().collect();
            case.events = sorted.iter().map(|&index| all[index].clone()).collect();
            let report = run(&correlator, &case).map_err(|error| format!("{name}: {error}"))?;
            let groups = incidents(&case, &report);
            let events = || given.iter().map(|&index| &all[index]);
            let is_critical = |event: &&Event| matches!(event.value(network::SEVERITY), Some(Value::Text(text)) if text == "critical");
            let is_correct =
                |event: &Event| fault.locations.contains(case.location(event.entity()));
            results.push(KnownIncident {
                hits: [
                    Hits::new(&fault, first_result(&groups, &report)),
                    Hits::new(&fault, Some(&earliest(&case, events().filter(is_critical)))),
                    Hits::new(&fault, Some(&earliest(&case, events()))),
                    Hits::new(&fault, Some(&most_events(&case, events()))),
                ],
                has_events: !given.is_empty(),
                has_correct_event: events().any(is_correct),
                kind: fault.kind,
            });
        }
        let files = hash_of_files(&arguments.format.files(directory)?)?;
        let _ = writeln!(lines, "dataset {name}, {} events, {files}", all.len());
    }
    let without_events = results.iter().filter(|result| !result.has_events).count();
    let _ = writeln!(
        lines,
        "\n{} faults, {without_events} without events",
        results.len()
    );
    lines += &table_of_known(&results, |_| true);
    for (index, name) in KNOWN_METHODS.iter().enumerate().skip(1) {
        let only = |a: usize, b: usize| {
            let only = results
                .iter()
                .filter(|result| result.hits[a].first > result.hits[b].first);
            only.count()
        };
        let _ = writeln!(
            lines,
            "  only rules correct {}, only {name} correct {}",
            only(0, index),
            only(index, 0)
        );
    }
    lines += "\nfaults with an event at a correct location\n";
    lines += &table_of_known(&results, |result| result.has_correct_event);
    lines += "\nfaults without an event at a correct location\n";
    lines += &table_of_known(&results, |result| !result.has_correct_event);
    let kinds: BTreeSet<&str> = results.iter().map(|result| result.kind.as_str()).collect();
    for kind in kinds {
        let _ = writeln!(lines, "\n{kind}");
        lines += &table_of_known(&results, |result| result.kind == kind);
    }
    Ok(lines)
}

const KNOWN_METHODS: [&str; 4] = [
    "rules",
    "first critical event",
    "first event",
    "most events",
];

/// The results of the methods in [`KNOWN_METHODS`] for the events of one fault.
struct KnownIncident {
    hits: [Hits; 4],
    has_events: bool,
    has_correct_event: bool,
    kind: String,
}

fn table_of_known(results: &[KnownIncident], filter: impl Fn(&KnownIncident) -> bool) -> String {
    let mut lines = String::new();
    for (index, name) in KNOWN_METHODS.iter().enumerate() {
        let mut all = Hits::default();
        for result in results.iter().filter(|result| filter(result)) {
            all.add(result.hits[index]);
        }
        let _ = write!(
            lines,
            "  {name:<20} first {}",
            percentage(all.first, all.faults)
        );
        if index == 0 {
            let three = percentage(all.first_three, all.faults);
            let (unexplained, tied) = (all.unexplained, all.tied);
            let _ = write!(
                lines,
                " ({unexplained} unexplained), tied {tied}, first three {three}"
            );
        }
        lines.push('\n');
    }
    lines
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
