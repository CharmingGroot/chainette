//! Reader for recorded metrics and calls of the services of an application with one fault.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use chainette::{Event, LinkEnd, Number, Timestamp, Topology};

use crate::calls::{Call, calls, percentile};
use crate::case::{Case, Fault, UNUSED};

/// The names of the file with the metrics. The first existing file is used.
const METRICS: [&str; 3] = ["simple_metrics.csv", "simple_data.csv", "data.csv"];
const INJECTION: &str = "inject_time.txt";
/// The calls between the services. The file is optional.
const TRACES: &str = "traces.csv";
/// The machine of each container. The file is optional.
const MACHINES: &str = "pod-node-1.csv";

const CALLS: &str = "calls";
/// Leads from a service to each service that no other service calls.
const ONLY_CALLER: &str = "only_caller";
/// The group of the services on the same machine.
const MACHINE: &str = "machine";

/// The value of an event that contains the size of the change: 1 is the limit, and 0 is the
/// median of the usual values.
pub const EXCESS: &str = "excess";
/// The value of an event that contains the seconds by which the largest value exceeds the median.
const ADDED: &str = "added";
/// The value of an event that contains a tenth of `added`. A service that waits longer for other
/// reasons, such as several calls in sequence, can still have a smaller cause.
const TENTH: &str = "added_tenth";
/// The value of an event that contains the other service of a slow connection.
const PEER: &str = "peer";
/// The value of an event that contains both services of a slow connection. The events of both
/// services have the same value.
const CONNECTION: &str = "connection";

/// Values are averaged over periods of this number of seconds.
const PERIOD: i64 = 15;
/// The smallest number of usual values that is required for a metric.
const MIN_USUAL_VALUES: usize = 10;
/// The factor between the 95th percentile of the usual values and the limit.
const ABOVE_USUAL: f64 = 1.2;
/// The number of consecutive periods that must be above the limit.
const HIGH_PERIODS: usize = 2;
/// An event is a repetition if the previous event with the same kind and entity occurred at
/// most this number of seconds before.
const REPETITION: i64 = 600;
/// Events that start at most this number of seconds after the injection belong to the fault.
const EFFECTS: i64 = 300;

/// A metric is high if it exceeds the median of the usual values by the factor `ratio` and by
/// the difference `difference`.
struct Metric {
    name: &'static str,
    kind: &'static str,
    ratio: f64,
    difference: f64,
}

const METRICS_USED: [Metric; 10] = [
    metric("latency-50", "slow", 2.0, 0.05),
    metric("latency-90", "slow", 2.0, 0.05),
    metric("latency", "slow", 2.0, 0.05),
    metric("error", "errors", 2.0, 0.3),
    metric("cpu", "cpu_high", 1.3, 4.0),
    metric("cpu-limit", "cpu_high", 1.3, 40.0),
    metric("mem", "memory_high", 1.3, 3e7),
    metric("diskio", "disk_busy", 5.0, 1e7),
    metric("socket", "connections_high", 1.8, 4.0),
    metric("restarts", "restarted", 1.0, 0.5),
];

const DELAY: Metric = metric("delay", "connection_slow", 6.0, 0.05);
const FAILURES: Metric = metric("failures", "calls_failed", 2.0, 1.0);

/// The number of consecutive failed calls that is an event even if there are only few calls.
const FAILED_CALLS: usize = 5;

const fn metric(name: &'static str, kind: &'static str, ratio: f64, difference: f64) -> Metric {
    Metric {
        name,
        kind,
        ratio,
        difference,
    }
}

pub struct Options {
    /// The path of the topology.
    pub topology: PathBuf,
    /// The minutes at the start of the recording that define the usual values.
    pub usual_time: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            topology: PathBuf::new(),
            usual_time: 10,
        }
    }
}

fn metrics_file(directory: &Path) -> PathBuf {
    let files = METRICS.map(|name| directory.join(name));
    let existing = files.iter().find(|path| path.exists());
    existing.unwrap_or(&files[0]).clone()
}

pub fn files(directory: &Path) -> Vec<PathBuf> {
    let mut files = vec![metrics_file(directory), directory.join(INJECTION)];
    let optional = [TRACES, MACHINES].map(|name| directory.join(name));
    files.extend(optional.into_iter().filter(|path| path.exists()));
    files
}

/// Returns the last three parts of the path, because the name of the directory is only the number
/// of the repetition.
pub fn name(directory: &Path) -> String {
    let parts = directory.iter().map(|part| part.to_string_lossy());
    let parts: Vec<_> = parts.collect();
    parts[parts.len().saturating_sub(3)..].join("/")
}

pub fn read(directory: &Path, options: &Options) -> Result<Case, String> {
    let topology = &options.topology;
    let text = |path: &Path| {
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let links = Topology::from_yaml(&text(topology)?).map_err(|errors| errors.to_string());
    let optional = |name: &str| {
        let path = directory.join(name);
        path.exists().then(|| text(&path)).transpose()
    };
    let machines = optional(MACHINES)?.unwrap_or_default();
    let links = links.and_then(|links| complete(&links, &machines));
    let links = links.map_err(|error| format!("{}: {error}", topology.display()))?;
    let traces = optional(TRACES)?;
    let files = Files {
        metrics: &text(&metrics_file(directory))?,
        traces: traces.as_deref(),
        injection: &text(&directory.join(INJECTION))?,
    };
    let usual_periods = i64::from(options.usual_time) * 60 / PERIOD;
    let usual_periods = usize::try_from(usual_periods).unwrap_or(usize::MAX);
    let case = known_fault(directory)
        .and_then(|(service, kind)| case(links, &files, usual_periods, service, kind));
    case.map_err(|error| format!("{}: {error}", directory.display()))
}

struct Files<'a> {
    metrics: &'a str,
    traces: Option<&'a str>,
    injection: &'a str,
}

fn case(
    topology: Topology,
    files: &Files,
    usual_periods: usize,
    service: String,
    fault: String,
) -> Result<Case, String> {
    let (start, mut series) = metrics(files.metrics)?;
    let services: BTreeSet<&str> = topology.entities().collect();
    series.retain(|series| services.contains(series.entity.as_str()));
    let mut failed = Vec::new();
    if let Some(traces) = files.traces {
        let (connections, changes) = connections(traces, start, &topology, usual_periods)?;
        series.extend(connections);
        failed = changes;
    }
    let injected = files.injection.trim().parse::<i64>();
    let injected = injected.map_err(|_| format!("`{INJECTION}` does not contain a time"))?;
    let mut events = Vec::new();
    let mut effects = Vec::new();
    for (index, change) in changes(&series, &failed, usual_periods)
        .into_iter()
        .enumerate()
    {
        let id = format!("e{index:03}");
        let at = start + change.at;
        if at + PERIOD > injected && at <= injected + EFFECTS {
            effects.push(id.clone());
        }
        let at = Timestamp::from_millis(at * 1000);
        let event = Event::new(id, change.kind, change.entity, at);
        let excess = Number::new(change.excess).ok_or("a change is not a number")?;
        let mut event = event.with_value(EXCESS, excess);
        if let Some(added) = change.added {
            let tenth = Number::new(added / 10.0).ok_or("a change is not a number")?;
            let added = Number::new(added).ok_or("a change is not a number")?;
            event = event.with_value(ADDED, added).with_value(TENTH, tenth);
        }
        events.push(match change.peer {
            Some(peer) => {
                let connection = connection(event.entity(), &peer);
                event
                    .with_value(PEER, peer)
                    .with_value(CONNECTION, connection)
            }
            None => event,
        });
    }
    Ok(Case {
        topology,
        events,
        faults: vec![Fault {
            kind: fault,
            events: effects,
            locations: service.split('+').map(str::to_owned).collect(),
        }],
        locations: BTreeMap::new(),
    })
}

/// Returns the service and the kind of the fault from a path such as `cart_delay/1`. A number at
/// the end of the name, such as in `cart_delay_1`, belongs to neither. If the fault is in the calls
/// between two services, the name contains both, such as `cart+shop_delay`.
fn known_fault(directory: &Path) -> Result<(String, String), String> {
    let group = directory.parent().and_then(Path::file_name);
    let group = group.unwrap_or_default().to_string_lossy();
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let group = match group.rsplit_once('_') {
        Some((name, number)) if is_number(number) => name,
        _ => &group,
    };
    let (service, kind) = group
        .rsplit_once('_')
        .ok_or("the name of the parent directory must be `<service>_<fault>`")?;
    Ok((service.to_owned(), kind.to_owned()))
}

/// Adds the links `only_caller` and the machines, and removes the other links.
fn complete(links: &Topology, machines: &str) -> Result<Topology, String> {
    let mut callers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut topology = Topology::builder().dependent(CALLS, LinkEnd::From);
    for (kind, from, to) in links.links().filter(|(kind, _, _)| *kind == CALLS) {
        topology = topology.link(from, kind, to);
        callers.entry(to).or_default().insert(from);
    }
    if callers.is_empty() {
        return Err(format!("the topology has no link `{CALLS}`"));
    }
    for (service, callers) in callers {
        if let [caller] = Vec::from_iter(callers)[..] {
            topology = topology.link(caller, ONLY_CALLER, service);
        }
    }
    for kind in [CALLS, ONLY_CALLER] {
        topology = topology.link(UNUSED[0], kind, UNUSED[1]);
    }
    topology = topology.member(MACHINE, UNUSED[0], UNUSED[0]);
    for (service, machine) in placements(machines, links) {
        topology = topology.member(MACHINE, machine, service);
    }
    topology.build().map_err(|errors| errors.to_string())
}

/// Returns the service and the machine of each container. The name of a container consists of the
/// service and an identifier, such as `cart-5d8f-x2x`.
fn placements<'a>(machines: &'a str, topology: &'a Topology) -> Vec<(&'a str, &'a str)> {
    let rows = machines
        .lines()
        .skip(1)
        .filter_map(|row| row.split_once(','));
    let placements = rows.filter_map(|(container, machine)| {
        let services = topology.entities().filter(|service| {
            let identifier = container.strip_prefix(service);
            identifier.is_some_and(|identifier| identifier.starts_with('-'))
        });
        Some((services.max_by_key(|service| service.len())?, machine))
    });
    placements.collect()
}

/// The averages of a metric for each period.
struct Series {
    metric: &'static Metric,
    entity: String,
    peer: Option<String>,
    averages: Vec<Option<f64>>,
}

/// A change of a metric to high values.
struct Change {
    /// The seconds since the start of the recording.
    at: i64,
    kind: &'static str,
    entity: String,
    peer: Option<String>,
    excess: f64,
    /// The additional seconds, if the metric is a duration.
    added: Option<f64>,
}

/// Returns the start of the recording and the metrics that are used.
fn metrics(text: &str) -> Result<(i64, Vec<Series>), String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let time = header.iter().position(|name| *name == "time");
    let time = time.ok_or("the column `time` is missing")?;
    let mut rows = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.split(',').nth(time) == Some("") {
            continue;
        }
        let row: Vec<Option<f64>> = line.split(',').map(|text| text.parse().ok()).collect();
        let at = row.get(time).copied().flatten();
        let at = at.filter(|_| row.len() == header.len());
        let at = at.ok_or_else(|| format!("row {} is not valid", index + 1))?;
        #[allow(clippy::cast_possible_truncation)]
        rows.push((at as i64, row));
    }
    let start = rows.first().map(|(at, _)| *at).ok_or("no rows")?;

    let mut series = Vec::new();
    for (column, name) in header.iter().enumerate() {
        let Some((entity, name)) = name.rsplit_once('_') else {
            continue;
        };
        let Some(metric) = METRICS_USED.iter().find(|metric| metric.name == name) else {
            continue;
        };
        let values = rows.iter().filter_map(|(at, row)| {
            let value = row[column].filter(|value| value.is_finite())?;
            Some((at - start, value))
        });
        series.push(Series {
            metric,
            entity: entity.to_owned(),
            peer: None,
            averages: averages(values),
        });
    }
    Ok((start, series))
}

/// Returns the delays and the failures of the calls to and from the services of the topology.
/// A delay belongs to both services of the connection. The changes are consecutive failed calls,
/// which are also found if a service has only few calls.
fn connections(
    traces: &str,
    start: i64,
    topology: &Topology,
    usual_periods: usize,
) -> Result<(Vec<Series>, Vec<Change>), String> {
    let services: BTreeMap<String, &str> = topology
        .entities()
        .map(|service| (service.to_ascii_lowercase(), service))
        .collect();
    let service = |name: &str| services.get(&name.to_ascii_lowercase()).copied();
    let calls = calls(traces, start, PERIOD)?;
    let mut series = Vec::new();
    for ((caller, called), delays) in calls.delays {
        for (entity, peer) in [(&caller, &called), (&called, &caller)] {
            let Some(entity) = service(entity) else {
                continue;
            };
            for averages in [&delays.medians, &delays.percentiles] {
                series.push(Series {
                    metric: &DELAY,
                    entity: entity.to_owned(),
                    peer: Some(peer.clone()),
                    averages: averages.clone(),
                });
            }
        }
    }
    for (name, averages) in calls.failures {
        if let Some(entity) = service(&name) {
            series.push(Series {
                metric: &FAILURES,
                entity: entity.to_owned(),
                peer: None,
                averages,
            });
        }
    }
    let mut changes = Vec::new();
    let usual = i64::try_from(usual_periods).unwrap_or(i64::MAX / PERIOD / 1000) * PERIOD * 1000;
    for (name, received) in &calls.received {
        let Some(entity) = service(name) else {
            continue;
        };
        if let Some((at, excess)) = failed_calls(received, usual) {
            changes.push(Change {
                at: at / 1000 / PERIOD * PERIOD,
                kind: FAILURES.kind,
                entity: entity.to_owned(),
                peer: None,
                excess,
                added: None,
            });
        }
    }
    Ok((series, changes))
}

/// Returns the time of the first of several consecutive failed calls, and their number relative to
/// the limit. Services that usually have as many consecutive failures are not included.
fn failed_calls(calls: &[Call], usual: i64) -> Option<(i64, f64)> {
    let mut failures = calls.split(|call| !call.has_failed);
    let failures = failures.find(|failures| failures.len() >= FAILED_CALLS)?;
    let is_usual = failures[FAILED_CALLS - 1].at < usual;
    #[allow(clippy::cast_precision_loss)]
    let excess = failures.len() as f64 / FAILED_CALLS as f64;
    (!is_usual).then_some((failures[0].at, excess))
}

/// Returns the same name for both services of a connection.
fn connection(service: &str, peer: &str) -> String {
    let mut services = [service, peer].map(str::to_ascii_lowercase);
    services.sort_unstable();
    services.join(" ")
}

/// Returns the changes to high values in the order of their times.
fn changes(series: &[Series], others: &[Change], usual_periods: usize) -> Vec<Change> {
    let mut found = BTreeMap::new();
    for change in others {
        let key = (change.at, change.kind, &change.entity, &change.peer);
        found.insert(key, (change.excess, change.added));
    }
    for series in series {
        for (at, excess, added) in high_periods(&series.averages, usual_periods, series.metric) {
            let key = (at, series.metric.kind, &series.entity, &series.peer);
            let largest: &mut (f64, Option<f64>) = found.entry(key).or_default();
            largest.0 = largest.0.max(excess);
            if ["slow", "connection_slow"].contains(&series.metric.kind) {
                largest.1 = Some(largest.1.unwrap_or(0.0).max(added));
            }
        }
    }
    let mut previous = BTreeMap::new();
    let changes = found.into_iter().filter(|((at, kind, entity, peer), _)| {
        let last = previous.insert((*kind, *entity, *peer), *at);
        last.is_none_or(|last| at - last > REPETITION)
    });
    let changes = changes.map(|((at, kind, entity, peer), (excess, added))| Change {
        at,
        kind,
        entity: entity.clone(),
        peer: peer.clone(),
        excess,
        added,
    });
    changes.collect()
}

/// Returns the average value of each period, or `None` for a period without values.
fn averages(values: impl Iterator<Item = (i64, f64)>) -> Vec<Option<f64>> {
    let mut sums: Vec<(f64, f64)> = Vec::new();
    for (at, value) in values {
        let period = usize::try_from(at / PERIOD).unwrap_or(0);
        if sums.len() <= period {
            sums.resize(period + 1, (0.0, 0.0));
        }
        sums[period].0 += value;
        sums[period].1 += 1.0;
    }
    let averages = sums.into_iter();
    averages
        .map(|(sum, count)| (count > 0.0).then_some(sum / count))
        .collect()
}

/// Returns the seconds at which the metric changes to high values, and the size of the change.
fn high_periods(
    averages: &[Option<f64>],
    usual_periods: usize,
    metric: &Metric,
) -> Vec<(i64, f64, f64)> {
    let (usual, others) = averages.split_at(usual_periods.min(averages.len()));
    let mut usual: Vec<f64> = usual.iter().copied().flatten().collect();
    if usual.len() < MIN_USUAL_VALUES {
        return Vec::new();
    }
    usual.sort_by(f64::total_cmp);
    let median = f64::midpoint(usual[(usual.len() - 1) / 2], usual[usual.len() / 2]);
    let highest = percentile(&usual, 95).unwrap_or(median);
    let limit = (median * metric.ratio)
        .max(median + metric.difference)
        .max(highest * ABOVE_USUAL);

    let mut found = Vec::new();
    let mut high = 0;
    let mut largest = 0.0_f64;
    let mut starts = (usual_periods as i64..).map(|period| period * PERIOD);
    for average in others {
        let end = starts.next().unwrap_or_default();
        match average.filter(|value| *value > limit) {
            Some(value) => {
                high += 1;
                largest = largest.max(value);
            }
            None => (high, largest) = (0, 0.0),
        }
        if high == HIGH_PERIODS {
            let excess = (largest - median) / (limit - median);
            let start = end - (HIGH_PERIODS as i64 - 1) * PERIOD;
            found.push((start, excess, largest - median));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use chainette::{Correlator, RuleSet};

    use super::*;
    use crate::score::{Score, first_events, incidents};

    const RULES: &str = include_str!("../rules/application.yaml");
    const TOPOLOGIES: [&str; 6] = [
        include_str!("../topologies/online-boutique.yaml"),
        include_str!("../topologies/train-ticket.yaml"),
        include_str!("../topologies/train-ticket-rcabench.yaml"),
        include_str!("../topologies/sock-shop.yaml"),
        include_str!("../topologies/hotel-reservation.yaml"),
        include_str!("../topologies/opentelemetry-demo.yaml"),
    ];
    const LINKS: &str = "links: [[web, calls, shop], [web, calls, search], [shop, calls, mail], \
                         [shop, calls, bank], [shop, calls, stock], [search, calls, stock]]";
    const START: i64 = 1_767_600_000;
    const INJECTED: i64 = 720;
    const END: i64 = 1500;
    const USUAL: usize = 40;

    /// Returns metrics with one row for each second. Each column has a usual value and a value
    /// for a period of time.
    fn metrics(columns: &[(&str, f64, f64, std::ops::Range<i64>)]) -> String {
        let names = columns.iter().map(|(name, ..)| format!(",{name}"));
        let mut text = format!("time{}\n", names.collect::<String>());
        for at in 0..END {
            text += &(START + at).to_string();
            for (_, usual, high, times) in columns {
                let value = if times.contains(&at) { high } else { usual };
                text += &format!(",{value}");
            }
            text.push('\n');
        }
        text
    }

    fn found(text: &str) -> Vec<(i64, &'static str, String)> {
        let changes = changes(&super::metrics(text).unwrap().1, &[], USUAL);
        let changes = changes.into_iter();
        changes
            .map(|change| (change.at, change.kind, change.entity))
            .collect()
    }

    fn links() -> Topology {
        complete(&Topology::from_yaml(LINKS).unwrap(), "").unwrap()
    }

    /// Returns whether the rules and the baseline `first event` find the cause.
    fn is_found(service: &str, metrics: &str) -> [bool; 2] {
        is_found_with(links(), service, metrics, None)
    }

    fn is_found_with(
        links: Topology,
        service: &str,
        metrics: &str,
        traces: Option<&str>,
    ) -> [bool; 2] {
        let files = Files {
            metrics,
            traces,
            injection: &(START + INJECTED).to_string(),
        };
        let case = case(links, &files, USUAL, service.into(), "delay".into()).unwrap();
        let rules = RuleSet::from_yaml(RULES).unwrap();
        let correlator = Correlator::new(rules, case.topology.clone()).unwrap();
        let as_of = Timestamp::from_millis((START + 10 * END) * 1000);
        let report = correlator.run(case.events.iter().cloned(), as_of).unwrap();
        let groups = incidents(&case, &report);
        [groups.as_slice(), &first_events(&case, &groups)].map(|groups| {
            let hits = Score::new(&case, groups).all;
            hits.first == 1 && hits.unexplained == 0
        })
    }

    #[test]
    fn two_high_periods_are_an_event_at_the_start_of_the_first_period() {
        let events = found(&metrics(&[
            ("shop_latency-90", 0.02, 0.5, 750..END),
            ("mail_latency-90", 0.02, 0.5, 750..765),
            ("bank_error", 0.0, 1.0, 780..810),
            ("bank_workload", 1.0, 90.0, 750..END),
        ]));
        let expected = [
            (750, "slow", "shop".to_owned()),
            (780, "errors", "bank".to_owned()),
        ];
        assert_eq!(events, expected);
    }

    #[test]
    fn the_limit_depends_on_the_usual_values() {
        let times = 750..END;
        let events = found(&metrics(&[
            ("a_latency-90", 0.200, 0.290, times.clone()),
            ("b_latency-90", 0.200, 0.390, times.clone()),
            ("c_latency-90", 0.001, 0.050, times.clone()),
            ("d_cpu", 30.0, 38.0, times.clone()),
            ("e_cpu", 30.0, 40.0, times.clone()),
            ("f_cpu", 1.0, 4.0, times.clone()),
            ("g_cpu-limit", 1.0, 40.0, times.clone()),
            ("h_cpu-limit", 1.0, 42.0, times),
        ]));
        let entities: Vec<&str> = events.iter().map(|(.., entity)| entity.as_str()).collect();
        assert_eq!(entities, ["e", "h"]);

        let mut text = metrics(&[("a_latency-90", 0.2, 0.5, 750..END)]);
        assert_eq!(found(&text).len(), 1);
        let peak = 100..160;
        for at in peak {
            let row = format!("{},0.2\n", START + at);
            text = text.replace(&row, &row.replace("0.2", "0.45"));
        }
        assert_eq!(found(&text), []);
    }

    #[test]
    fn the_first_periods_define_the_usual_values() {
        let text = metrics(&[("shop_latency", 0.02, 0.5, 330..END)]);
        let series = super::metrics(&text).unwrap().1;
        let times = |usual| -> Vec<i64> {
            let changes = changes(&series, &[], usual);
            changes.iter().map(|change| change.at).collect()
        };
        assert_eq!(times(20), [330]);
        assert!(times(40).is_empty());
        assert!(times(9).is_empty());
    }

    #[test]
    fn a_repetition_within_ten_minutes_is_not_an_event() {
        let mut text = metrics(&[("shop_latency-90", 0.02, 0.5, 750..780)]);
        for at in (900..930).chain(1410..1440) {
            let row = format!("{},0.02\n", START + at);
            text = text.replace(&row, &row.replace("0.02", "0.5"));
        }
        let times: Vec<i64> = found(&text).iter().map(|(at, ..)| *at).collect();
        assert_eq!(times, [750]);
        let text = text.replace(&format!("{},0.5\n", START + 900), "");
        assert_eq!(found(&text).len(), 1);
    }

    #[test]
    fn empty_values_are_not_used() {
        let text = metrics(&[("shop_latency-90", 0.02, 0.5, 750..END)]);
        assert_eq!(found(&text.replace(",0.5\n", ",\n")), []);
        assert_eq!(found(&text.replace(",0.02\n", ",\n")), []);
        assert_eq!(found(&format!("{text},9.0\n,9.0\n")), found(&text));
    }

    #[test]
    fn a_slow_service_is_the_cause_of_its_slow_callers() {
        let metrics = metrics(&[
            ("web_latency-90", 0.1, 2.0, 720..END),
            ("shop_latency-90", 0.05, 1.0, 735..END),
            ("stock_latency-50", 0.005, 0.4, 750..END),
        ]);
        assert_eq!(is_found("stock", &metrics), [true, false]);
        assert_eq!(is_found("web", &metrics), [false, true]);
    }

    #[test]
    fn the_caller_is_the_cause_if_several_services_that_only_it_calls_are_slow() {
        let slow = |shop: i64, mail: i64, bank: i64, stock: i64| {
            metrics(&[
                ("mail_latency-90", 0.005, 0.2, mail..END),
                ("bank_latency-90", 0.005, 0.2, bank..END),
                ("shop_latency-90", 0.1, 2.0, shop..END),
                ("stock_latency-90", 0.005, 0.2, stock..END),
            ])
        };
        assert_eq!(is_found("shop", &slow(735, 720, 720, 765)), [true, false]);
        assert_eq!(is_found("shop", &slow(735, 720, 720, END)), [true, false]);
        assert_eq!(is_found("shop", &slow(720, 750, 750, 765)), [true, true]);
        assert_eq!(is_found("shop", &slow(720, 705, 780, END)), [true, false]);
    }

    #[test]
    fn a_resource_explains_a_slow_service() {
        let metrics = metrics(&[
            ("web_latency-90", 0.1, 2.0, 720..END),
            ("stock_cpu", 5.0, 90.0, 735..END),
            ("stock_mem", 1e8, 3e8, 765..END),
            ("stock_latency-90", 0.005, 0.4, 750..END),
        ]);
        assert_eq!(is_found("stock", &metrics), [true, false]);
        for name in ["stock_cpu", "stock_socket"] {
            let metrics = self::metrics(&[
                (name, 5.0, 90.0, 720..END),
                ("stock_latency-90", 0.005, 0.4, 750..END),
            ]);
            assert_eq!(is_found("stock", &metrics), [true, true]);
        }
    }

    /// Returns one call for each second and connection. The delay in milliseconds and the status
    /// code change at 720 seconds.
    fn traces(connections: &[(&str, &str, i64, &str)]) -> String {
        let mut text = "time,traceID,spanID,serviceName,methodName,operationName,startTimeMillis,\
                        startTime,duration,statusCode,parentSpanID\n"
            .to_owned();
        for at in 0..END {
            let ms = (START + at) * 1000;
            for (index, (caller, called, delay, status)) in connections.iter().enumerate() {
                let (delay, status) = if at < INJECTED {
                    (1, "200")
                } else {
                    (*delay, *status)
                };
                let (id, us) = (format!("{at}-{index}"), (delay + 5) * 1000);
                text += &format!(",,{id},{caller},,get,{ms},,{us},200,\n");
                text += &format!(",,{id}-called,{called},,get,{ms},,5000,{status},{id}\n");
            }
        }
        text
    }

    #[test]
    fn a_large_change_of_a_resource_explains_the_services_on_the_same_machine() {
        let metrics = metrics(&[
            ("mail_latency-90", 0.1, 0.25, 720..END),
            ("bank_latency-90", 0.1, 0.25, 720..END),
            ("stock_cpu", 5.0, 90.0, 735..END),
        ]);
        let topology =
            |machines: &str| complete(&Topology::from_yaml(LINKS).unwrap(), machines).unwrap();
        let same = "POD,NODE_NAME\nstock-1-a,m1\nmail-1-a,m1\nbank-1-a,m1\nother-1-a,m1\n";
        let found = |machines: &str| is_found_with(topology(machines), "stock", &metrics, None);
        assert_eq!(found(same), [true, false]);
        assert_eq!(
            found(&same.replace("mail-1-a,m1", "mail-1-a,m2")),
            [true, false]
        );
        assert_eq!(
            found(&same.replace("stock-1-a,m1", "stock-1-a,m2")),
            [false, false]
        );
    }

    #[test]
    fn a_resource_does_not_affect_callers_if_the_service_is_not_slow() {
        let text = metrics(&[
            ("mail_cpu", 10.0, 90.0, 750..END),
            ("bank_latency-90", 0.02, 0.5, 750..END),
            ("shop_latency-90", 0.02, 0.5, 750..END),
            ("web_latency-90", 0.02, 0.5, 750..END),
        ]);
        assert!(is_found("bank", &text)[0]);
    }

    #[test]
    fn a_container_belongs_to_the_service_with_the_longest_name() {
        let links = Topology::from_yaml("links: [[order, calls, order-other]]").unwrap();
        let machines = "POD,NODE_NAME\norder-other-5d-x2,m1\norder-7c-b1,m2\norders-1-a,m3\n";
        let expected = [("order-other", "m1"), ("order", "m2")];
        assert_eq!(placements(machines, &links), expected);
    }

    #[test]
    fn a_much_shorter_delay_does_not_explain_a_slow_caller() {
        let found = |stock: f64| {
            let metrics = metrics(&[
                ("web_latency-90", 0.1, 5.1, 720..END),
                ("shop_latency-90", 0.05, 5.05, 735..END),
                ("stock_latency-90", 0.005, stock, 735..END),
            ]);
            ["shop", "stock"].map(|service| is_found(service, &metrics)[0])
        };
        assert_eq!(found(0.45), [true, false]);
        assert_eq!(found(0.65), [false, true]);
    }

    #[test]
    fn a_long_delay_causes_errors_of_the_callers() {
        let found = |stock: f64| {
            let metrics = metrics(&[
                ("web_error", 0.0, 9.0, 735..END),
                ("shop_error", 0.0, 9.0, 735..END),
                ("stock_latency-90", 0.005, stock, 720..END),
            ]);
            is_found("stock", &metrics)[0]
        };
        assert!(found(1.1));
        assert!(!found(0.9));
    }

    #[test]
    fn a_restarted_service_is_the_cause_of_failures_of_its_callers() {
        let text = |restarts: f64| {
            metrics(&[
                ("web_error", 0.0, 9.0, 720..END),
                ("shop_error", 0.0, 9.0, 720..END),
                ("stock_restarts", 3.0, restarts, 750..END),
            ])
        };
        assert_eq!(is_found("stock", &text(4.0)), [true, false]);
        assert_eq!(is_found("stock", &text(3.0)), [false, false]);
    }

    #[test]
    fn one_slow_connection_identifies_one_of_its_services() {
        let metrics = metrics(&[
            ("web_latency-90", 0.1, 2.1, 735..END),
            ("shop_latency-90", 0.05, 2.05, 720..END),
        ]);
        let slow = traces(&[("web", "shop", 1, "200"), ("shop", "stock", 2000, "200")]);
        let found = |service| is_found_with(links(), service, &metrics, Some(&slow))[0];
        assert!(found("shop+stock"));
        assert!(!found("web+bank"));
    }

    #[test]
    fn a_slow_connection_without_another_reason_identifies_both_services() {
        let slow = traces(&[("web", "Shop", 1, "200"), ("Shop", "stock", 2000, "200")]);
        let found = |service, kind, high| {
            let metrics = metrics(&[(kind, 0.1, high, 735..END)]);
            is_found_with(links(), service, &metrics, Some(&slow))[0]
        };
        assert!(found("shop+stock", "web_latency-90", 0.1));
        assert!(!found("shop", "web_latency-90", 0.1));
        assert!(!found("stock", "web_latency-90", 0.1));
        assert!(found("shop", "shop_latency-90", 2.1));
        assert!(found("stock", "stock_restarts", 1.1));
    }

    #[test]
    fn slow_connections_identify_the_service_with_the_slow_network() {
        let metrics = metrics(&[
            ("stock_latency-90", 0.005, 0.2, 720..END),
            ("web_latency-90", 0.1, 2.0, 720..END),
            ("shop_latency-90", 0.05, 1.0, 735..END),
        ]);
        let slow = traces(&[
            ("web", "Shop", 200, "200"),
            ("shop", "stock", 200, "200"),
            ("search", "stock", 1, "200"),
        ]);
        let found = |traces| is_found_with(links(), "shop", &metrics, traces)[0];
        assert!(!found(None));
        assert!(found(Some(&slow)));
    }

    #[test]
    fn failed_calls_identify_the_failed_service() {
        let metrics = metrics(&[
            ("web_error", 0.0, 9.0, 720..END),
            ("shop_error", 0.0, 9.0, 720..END),
        ]);
        let failed = traces(&[("shop", "Bank", 1, "500"), ("web", "unknown", 1, "500")]);
        let found = |traces| is_found_with(links(), "bank", &metrics, traces)[0];
        assert!(!found(None));
        assert!(found(Some(&failed)));
    }

    #[test]
    fn five_consecutive_failed_calls_are_an_event() {
        let found = |outcomes: &str| {
            let calls = outcomes.chars().zip(1..);
            let calls = calls.map(|(outcome, minute)| Call {
                at: minute * 60_000,
                has_failed: outcome == 'x',
            });
            failed_calls(&calls.collect::<Vec<_>>(), 8 * 60_000)
        };
        assert_eq!(found("......xxxxx.xxxxxx"), Some((7 * 60_000, 1.0)));
        assert_eq!(found("........xxxxxxxxxx"), Some((9 * 60_000, 2.0)));
        assert_eq!(found("........xxxx.xxxx."), None);
        assert_eq!(found("..xxxxx....xxxxxxx"), None);
        assert_eq!(found("..xxxxxx"), None);
        assert_eq!(found("...xxxxx"), Some((4 * 60_000, 1.0)));
    }

    #[test]
    fn a_service_with_few_calls_can_have_failed_calls() {
        let header = "spanID,parentSpanID,serviceName,operationName,startTimeMillis,duration,\
                      statusCode\n";
        let failed = |number: i64| {
            let calls = (0..END / 60).map(|minute| {
                let at = minute * 60;
                let is_failed = at >= INJECTED && at < INJECTED + number * 60;
                let status = if is_failed { 503 } else { 200 };
                format!("{minute},,Bank,,{},5000,{status}\n", (START + at) * 1000)
            });
            let traces = format!("{header}{}", calls.collect::<String>());
            let metrics = metrics(&[("web_latency-90", 0.1, 0.1, 0..END)]);
            is_found_with(links(), "bank", &metrics, Some(&traces))[0]
        };
        assert!(failed(5));
        assert!(!failed(4));
    }

    #[test]
    fn the_excess_is_the_change_relative_to_the_limit() {
        let text = metrics(&[
            ("a_cpu", 10.0, 22.0, 750..END),
            ("a_mem", 1e8, 4e8, 750..765),
        ]);
        let changes = changes(&super::metrics(&text).unwrap().1, &[], USUAL);
        let changes: Vec<_> = changes.iter().map(|c| (c.kind, c.excess)).collect();
        assert_eq!(changes, [("cpu_high", 3.0)]);
    }

    #[test]
    fn a_slow_period_contains_the_additional_seconds() {
        let text = metrics(&[
            ("a_latency-50", 0.25, 1.25, 750..END),
            ("a_latency-90", 0.5, 2.5, 750..END),
            ("b_cpu", 10.0, 90.0, 750..END),
        ]);
        let changes = changes(&super::metrics(&text).unwrap().1, &[], USUAL);
        let changes: Vec<_> = changes.iter().map(|c| (c.kind, c.added)).collect();
        assert_eq!(changes, [("cpu_high", None), ("slow", Some(2.0))]);
    }

    #[test]
    fn only_events_after_the_injection_belong_to_the_fault() {
        let times = [630, 705, 720, 1020, 1035];
        let names = times.map(|at| format!("s{at}_latency-90"));
        let columns: Vec<_> = names
            .iter()
            .zip(times)
            .map(|(name, at)| (name.as_str(), 0.02, 0.5, at..END))
            .collect();
        let services = times.map(|at| format!("[s{at}, calls, db]"));
        let topology = format!("links: [{}]", services.join(", "));
        let topology = Topology::from_yaml(&topology).unwrap();
        let injection = format!("{}\n", START + INJECTED);
        let case = |injection| {
            let files = Files {
                metrics: &metrics(&columns),
                traces: None,
                injection,
            };
            case(topology.clone(), &files, USUAL, "shop".into(), "cpu".into())
        };
        let known = case(&injection).unwrap();
        assert_eq!(known.events.len(), 5);
        assert_eq!(known.faults[0].events, ["e002", "e003"]);
        assert!(case("soon").is_err());
        let other = Topology::from_yaml("links: [[s720, calls, db]]").unwrap();
        let files = Files {
            metrics: &metrics(&columns),
            traces: None,
            injection: &injection,
        };
        let other = super::case(other, &files, USUAL, "shop".into(), "cpu".into());
        assert_eq!(other.unwrap().events.len(), 1);
    }

    #[test]
    fn a_topology_file_defines_the_only_callers() {
        let topology = links();
        let only = topology.links().filter(|(kind, ..)| *kind == ONLY_CALLER);
        let only: Vec<_> = only.map(|(_, from, to)| (from, to)).collect();
        let expected = [
            ("shop", "bank"),
            ("shop", "mail"),
            (UNUSED[0], UNUSED[1]),
            ("web", "search"),
            ("web", "shop"),
        ];
        assert_eq!(BTreeSet::from_iter(only), BTreeSet::from(expected));
        let other = Topology::from_yaml("links: [[a, uses, b]]").unwrap();
        assert!(complete(&other, "").is_err());
        for text in TOPOLOGIES {
            let topology = complete(&Topology::from_yaml(text).unwrap(), "").unwrap();
            let rules = RuleSet::from_yaml(RULES).unwrap();
            Correlator::new(rules, topology).unwrap();
        }
    }

    #[test]
    fn the_path_contains_the_service_and_the_fault() {
        let path = Path::new("data/part/ts-order-service_delay/2");
        assert_eq!(name(path), "part/ts-order-service_delay/2");
        let expected = ("ts-order-service".to_owned(), "delay".to_owned());
        assert_eq!(known_fault(path), Ok(expected.clone()));
        let repeated = Path::new("data/part/ts-order-service_delay_1/2");
        assert_eq!(known_fault(repeated), Ok(expected));
        assert!(known_fault(Path::new("data/2")).is_err());
    }

    #[test]
    fn a_file_with_missing_values_is_an_error() {
        for text in [
            "",
            "a_cpu\n1\n",
            "time,a_cpu\n",
            "time,a_cpu\n1\n",
            "time,a_cpu\nx,1\n",
        ] {
            assert!(super::metrics(text).is_err(), "{text}");
        }
    }
}
