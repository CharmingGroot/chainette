//! Reader for recorded metrics of the services of an application with one fault.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use chainette::{Event, LinkEnd, Timestamp, Topology};

use crate::case::{Case, Fault, UNUSED};

const METRICS: &str = "simple_metrics.csv";
const INJECTION: &str = "inject_time.txt";

const CALLS: &str = "calls";
/// Leads from a service to each service that no other service calls.
const ONLY_CALLER: &str = "only_caller";

/// Values are averaged over periods of this number of seconds.
const PERIOD: i64 = 15;
/// The number of periods at the start of the recording that define the usual values.
const USUAL_PERIODS: usize = 40;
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

const METRICS_USED: [Metric; 7] = [
    metric("latency-50", "slow", 2.0, 0.005),
    metric("latency-90", "slow", 2.0, 0.01),
    metric("error", "errors", 2.0, 0.3),
    metric("cpu", "cpu_high", 1.3, 4.0),
    metric("mem", "memory_high", 1.3, 3e7),
    metric("diskio", "disk_busy", 5.0, 1e7),
    metric("socket", "connections_high", 1.8, 4.0),
];

const fn metric(name: &'static str, kind: &'static str, ratio: f64, difference: f64) -> Metric {
    Metric {
        name,
        kind,
        ratio,
        difference,
    }
}

pub fn files(directory: &Path) -> Vec<PathBuf> {
    vec![directory.join(METRICS), directory.join(INJECTION)]
}

/// Returns the last three parts of the path, because the name of the directory is only the number
/// of the repetition.
pub fn name(directory: &Path) -> String {
    let parts = directory.iter().map(|part| part.to_string_lossy());
    let parts: Vec<_> = parts.collect();
    parts[parts.len().saturating_sub(3)..].join("/")
}

pub fn read(directory: &Path, topology: &Path) -> Result<Case, String> {
    let text = |path: &Path| {
        fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let links = Topology::from_yaml(&text(topology)?).map_err(|errors| errors.to_string());
    let links = links.and_then(|links| with_only_callers(&links));
    let links = links.map_err(|error| format!("{}: {error}", topology.display()))?;
    let metrics = text(&directory.join(METRICS))?;
    let injection = text(&directory.join(INJECTION))?;
    let case = known_fault(directory)
        .and_then(|(service, kind)| case(links, &metrics, &injection, service, kind));
    case.map_err(|error| format!("{}: {error}", directory.display()))
}

fn case(
    topology: Topology,
    metrics: &str,
    injection: &str,
    service: String,
    fault: String,
) -> Result<Case, String> {
    let (start, changes) = changes(metrics)?;
    let injected = injection.trim().parse::<i64>();
    let injected = injected.map_err(|_| format!("`{INJECTION}` does not contain a time"))?;
    let mut events = Vec::new();
    let mut effects = Vec::new();
    for (index, (at, kind, entity)) in changes.into_iter().enumerate() {
        let id = format!("e{index:03}");
        let at = start + at;
        if at + PERIOD > injected && at <= injected + EFFECTS {
            effects.push(id.clone());
        }
        let at = Timestamp::from_millis(at * 1000);
        events.push(Event::new(id, kind, entity, at));
    }
    Ok(Case {
        topology,
        events,
        faults: vec![Fault {
            kind: fault,
            events: effects,
            locations: BTreeSet::from([service]),
        }],
        locations: BTreeMap::new(),
    })
}

/// Returns the service and the kind of the fault from a path such as `cart_delay/1`. A number at
/// the end of the name, such as in `cart_delay_1`, belongs to neither.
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

fn with_only_callers(links: &Topology) -> Result<Topology, String> {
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
    topology.build().map_err(|errors| errors.to_string())
}

/// The seconds since the start of the recording, the kind and the entity of an event.
type Change = (i64, &'static str, String);

/// Returns the start of the recording and the changes to high values in the order of their times.
fn changes(text: &str) -> Result<(i64, Vec<Change>), String> {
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

    let mut found = BTreeSet::new();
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
        for at in high_periods(&averages(values), metric) {
            found.insert((at, metric.kind, entity.to_owned()));
        }
    }
    let mut previous = BTreeMap::new();
    let changes = found.into_iter().filter(|(at, kind, entity)| {
        let last = previous.insert((*kind, entity.clone()), *at);
        last.is_none_or(|last| at - last > REPETITION)
    });
    Ok((start, changes.collect()))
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

/// Returns the seconds at which the metric changes to high values.
fn high_periods(averages: &[Option<f64>], metric: &Metric) -> Vec<i64> {
    let (usual, others) = averages.split_at(USUAL_PERIODS.min(averages.len()));
    let mut usual: Vec<f64> = usual.iter().copied().flatten().collect();
    if usual.len() < MIN_USUAL_VALUES {
        return Vec::new();
    }
    usual.sort_by(f64::total_cmp);
    let median = f64::midpoint(usual[(usual.len() - 1) / 2], usual[usual.len() / 2]);
    let percentile = usual[(usual.len() - 1) * 95 / 100];
    let limit = (median * metric.ratio)
        .max(median + metric.difference)
        .max(percentile * ABOVE_USUAL);

    let mut found = Vec::new();
    let mut high = 0;
    let mut starts = (USUAL_PERIODS as i64..).map(|period| period * PERIOD);
    for average in others {
        let end = starts.next().unwrap_or_default();
        high = if average.is_some_and(|value| value > limit) {
            high + 1
        } else {
            0
        };
        if high == HIGH_PERIODS {
            found.push(end - (HIGH_PERIODS as i64 - 1) * PERIOD);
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
    const TOPOLOGIES: [&str; 2] = [
        include_str!("../topologies/online-boutique.yaml"),
        include_str!("../topologies/train-ticket.yaml"),
    ];
    const LINKS: &str = "links: [[web, calls, shop], [web, calls, search], [shop, calls, mail], \
                         [shop, calls, bank], [shop, calls, stock], [search, calls, stock]]";
    const START: i64 = 1_767_600_000;
    const INJECTED: i64 = 720;
    const END: i64 = 1500;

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

    fn found(metrics: &str) -> Vec<(i64, &'static str, String)> {
        changes(metrics).unwrap().1
    }

    fn links() -> Topology {
        with_only_callers(&Topology::from_yaml(LINKS).unwrap()).unwrap()
    }

    /// Returns whether the rules and the baseline `first event` find the cause.
    fn is_found(service: &str, metrics: &str) -> [bool; 2] {
        let injection = (START + INJECTED).to_string();
        let case = case(links(), metrics, &injection, service.into(), "delay".into()).unwrap();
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
            ("a_latency-90", 0.020, 0.029, times.clone()),
            ("b_latency-90", 0.020, 0.039, times.clone()),
            ("c_latency-90", 0.001, 0.010, times.clone()),
            ("d_cpu", 30.0, 38.0, times.clone()),
            ("e_cpu", 30.0, 40.0, times.clone()),
            ("f_cpu", 1.0, 4.0, times),
        ]));
        let entities: Vec<&str> = events.iter().map(|(.., entity)| entity.as_str()).collect();
        assert_eq!(entities, ["e"]);

        let mut text = metrics(&[("a_latency-90", 0.02, 0.05, 750..END)]);
        assert_eq!(found(&text).len(), 1);
        let peak = 100..160;
        for at in peak {
            let row = format!("{},0.02\n", START + at);
            text = text.replace(&row, &row.replace("0.02", "0.045"));
        }
        assert_eq!(found(&text), []);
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

    #[test]
    fn only_events_after_the_injection_belong_to_the_fault() {
        let times = [630, 705, 720, 1020, 1035];
        let names = times.map(|at| format!("s{at}_latency-90"));
        let columns: Vec<_> = names
            .iter()
            .zip(times)
            .map(|(name, at)| (name.as_str(), 0.02, 0.5, at..END))
            .collect();
        let injection = format!("{}\n", START + INJECTED);
        let case = |injection| {
            let metrics = metrics(&columns);
            case(links(), &metrics, injection, "shop".into(), "cpu".into())
        };
        let known = case(&injection).unwrap();
        assert_eq!(known.events.len(), 5);
        assert_eq!(known.faults[0].events, ["e002", "e003"]);
        assert!(case("soon").is_err());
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
        assert!(with_only_callers(&other).is_err());
        for text in TOPOLOGIES {
            let topology = with_only_callers(&Topology::from_yaml(text).unwrap()).unwrap();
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
            assert!(changes(text).is_err(), "{text}");
        }
    }
}
