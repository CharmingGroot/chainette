//! Datasets of the generator `samyama-ai/telecom-synthetic-data-generator`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use chainette::{Event, Timestamp, Topology};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::case::{Case, Fault, UNUSED};

const FILES: [&str; 4] = [
    "nodes.jsonl",
    "edges.jsonl",
    "ground_truth.jsonl",
    "manifest.json",
];

/// The management system, which is connected to the core devices of the main site.
const ORIGIN: &str = "management";
/// The kinds of links that the rules can use.
const LINK_KINDS: [&str; 11] = [
    "path",
    "cable",
    "carries",
    "hosts",
    "near",
    "serves",
    "card_isolates",
    "site_isolates",
    "site_carries",
    "site_serves",
    "near_site",
];
/// The value of an event that contains the severity of the alarm. The rules do not use it.
pub const SEVERITY: &str = "severity";
const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;

#[derive(Default)]
pub struct Options {
    /// The time between the starts of two faults, or `None` for the time in the dataset.
    pub interval: Option<i64>,
    /// The percentage of the cables that the topology does not contain.
    pub unknown_cables: usize,
    /// Whether the paths of the topology contain only one path to each device.
    pub single_path: bool,
    /// Whether each fault has the alarms of its incident in the dataset.
    pub known_incidents: bool,
}

#[derive(Deserialize)]
#[serde(tag = "label")]
enum Node {
    Device {
        id: String,
        role: Role,
    },
    Alarm {
        id: String,
        alarm_type: String,
        probable_cause: String,
        perceived_severity: String,
        raised_at: i64,
        scenario: String,
        service_affecting: bool,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Role {
    Core,
    Aggregation,
    Access,
    Ran,
}

#[derive(Deserialize)]
struct Edge {
    src: String,
    rel: String,
    dst: String,
}

#[derive(Deserialize)]
struct Truth {
    alarms: Vec<String>,
    fault: String,
    fault_type: String,
    resources: Vec<String>,
    split: String,
}

#[derive(Deserialize)]
struct Manifest {
    config: Config,
    noc_pop: String,
}

#[derive(Deserialize)]
struct Config {
    slot_hours: i64,
}

/// Returns the files of a dataset.
pub fn files(directory: &Path) -> Vec<PathBuf> {
    FILES.map(|name| directory.join(name)).to_vec()
}

pub fn read(directory: &Path, options: &Options) -> Result<Case, String> {
    let mut texts = Vec::new();
    for path in files(directory) {
        let text = fs::read_to_string(&path);
        texts.push(text.map_err(|error| format!("{}: {error}", path.display()))?);
    }
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    parse([texts[0], texts[1], texts[2], texts[3]], options)
}

/// Creates a case from the texts of the files in the order of [`FILES`].
fn parse([nodes, edges, truth, manifest]: [&str; 4], options: &Options) -> Result<Case, String> {
    let manifest: Manifest =
        serde_json::from_str(manifest).map_err(|error| format!("{}: {error}", FILES[3]))?;
    let nodes = lines(FILES[0], nodes)?;
    let edges = lines(FILES[1], edges)?;
    case(&nodes, &edges, lines(FILES[2], truth)?, &manifest, options)
}

fn lines<T: DeserializeOwned>(name: &str, text: &str) -> Result<Vec<T>, String> {
    let lines = (1..).zip(text.lines());
    let entries = lines.map(|(number, line)| {
        serde_json::from_str(line).map_err(|error| format!("{name}:{number}: {error}"))
    });
    entries.collect()
}

fn case(
    nodes: &[Node],
    edges: &[Edge],
    truth: Vec<Truth>,
    manifest: &Manifest,
    options: &Options,
) -> Result<Case, String> {
    let network = Network::new(nodes, edges, options.unknown_cables);
    let shift = options.interval.map_or(0, |interval| {
        manifest.config.slot_hours * HOUR - interval * MINUTE
    });
    let raised_on = relation(edges, "RAISED_ON");
    let raised_on: BTreeMap<&str, &str> = raised_on.collect();
    let mut alarms = Vec::new();
    for node in nodes {
        let Node::Alarm {
            id,
            alarm_type,
            probable_cause,
            perceived_severity,
            raised_at,
            scenario,
            service_affecting,
        } = node
        else {
            continue;
        };
        let number = scenario.rsplit('-').next().and_then(|n| n.parse().ok());
        let number: i64 = number.ok_or_else(|| format!("`{scenario}` has no number"))?;
        let entity = *raised_on
            .get(id.as_str())
            .ok_or_else(|| format!("`{id}` has no resource"))?;
        let is_port = network.card_of.contains_key(entity);
        let kind = kind(alarm_type, probable_cause, *service_affecting, is_port);
        let at = raised_at - number * shift;
        alarms.push((at, entity, kind, id.as_str(), perceived_severity));
    }
    // The ids in the dataset contain the number of the fault.
    alarms.sort_unstable();
    let mut ids = BTreeMap::new();
    let mut events = Vec::new();
    for (number, (at, entity, kind, id, severity)) in alarms.into_iter().enumerate() {
        let new = format!("a{number:05}");
        let event = Event::new(&new, kind, entity, Timestamp::from_millis(at));
        events.push(event.with_value(SEVERITY, severity.as_str()));
        ids.insert(id, new);
    }
    let mut members: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (alarm, incident) in relation(edges, "PART_OF") {
        members.entry(incident).or_default().push(alarm);
    }
    let truth = truth
        .into_iter()
        .filter(|truth| !options.known_incidents || truth.split == "eval");
    let faults = truth.map(|truth| Fault {
        events: if options.known_incidents {
            let incident = format!("inc:{}", truth.fault);
            let alarms = members.get(incident.as_str()).into_iter().flatten();
            alarms.filter_map(|id| ids.get(id).cloned()).collect()
        } else {
            let alarms = truth.alarms.iter();
            alarms
                .filter_map(|id| ids.get(id.as_str()).cloned())
                .collect()
        },
        locations: truth
            .resources
            .iter()
            .flat_map(|resource| network.locations(resource))
            .map(str::to_owned)
            .collect(),
        kind: truth.fault_type,
    });
    Ok(Case {
        faults: faults.collect(),
        events,
        topology: network.topology(&manifest.noc_pop, options.single_path)?,
        locations: network
            .parts()
            .map(|(part, device)| (part.to_owned(), device.to_owned()))
            .collect(),
    })
}

/// Returns the kind of an alarm. The kind depends only on fields of the alarm.
fn kind(alarm_type: &str, cause: &str, affects_service: bool, is_port: bool) -> &'static str {
    match (alarm_type, cause) {
        (_, "communicationsSubsystemFailure") => "unreachable",
        _ if affects_service => "service_degraded",
        ("equipmentAlarm" | "processingErrorAlarm", _) | (_, "transmitterFailure") => "fault",
        ("communicationsAlarm", _) if is_port => "signal_lost",
        ("communicationsAlarm", _) => "neighbor_lost",
        _ => "measurement",
    }
}

fn relation<'a>(edges: &'a [Edge], kind: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let edges = edges.iter().filter(move |edge| edge.rel == kind);
    edges.map(|edge| (edge.src.as_str(), edge.dst.as_str()))
}

struct Network<'a> {
    roles: BTreeMap<&'a str, Role>,
    site_of: BTreeMap<&'a str, &'a str>,
    device_of: BTreeMap<&'a str, &'a str>,
    card_of: BTreeMap<&'a str, &'a str>,
    cables: Vec<(&'a str, &'a str)>,
    site_links: BTreeSet<(&'a str, &'a str)>,
    services: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

impl<'a> Network<'a> {
    fn new(nodes: &'a [Node], edges: &'a [Edge], unknown_cables: usize) -> Self {
        let roles = nodes.iter().filter_map(|node| match node {
            Node::Device { id, role } => Some((id.as_str(), *role)),
            _ => None,
        });
        let reversed = |kind| relation(edges, kind).map(|(from, to)| (to, from)).collect();
        let mut services: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (service, device) in relation(edges, "DEPENDS_ON") {
            services.entry(service).or_default().insert(device);
        }
        Self {
            roles: roles.collect(),
            site_of: reversed("HOSTS"),
            device_of: reversed("HAS_CARD"),
            card_of: reversed("HAS_PORT"),
            cables: known_cables(relation(edges, "CONNECTS").collect(), unknown_cables),
            site_links: relation(edges, "LINK").collect(),
            services,
        }
    }

    /// Returns the cards and ports with their devices.
    fn parts(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let cards = self.device_of.iter().map(|(&card, &device)| (card, device));
        let ports = self.card_of.iter();
        cards.chain(ports.map(|(&port, card)| (port, self.device_of[card])))
    }

    fn device(&self, resource: &'a str) -> &'a str {
        let card = self.card_of.get(resource).copied().unwrap_or(resource);
        self.device_of.get(card).copied().unwrap_or(card)
    }

    /// Returns the device of a resource, or a site with its devices.
    fn locations(&self, resource: &'a str) -> Vec<&'a str> {
        let devices = self.site_of.iter().filter(|(_, site)| **site == resource);
        let devices = devices.map(|(&device, _)| device);
        devices.chain([self.device(resource)]).collect()
    }

    /// Returns whether two devices are at the same site or at neighboring sites.
    fn is_near(&self, a: &str, b: &str) -> bool {
        let (a, b) = (self.site_of[a], self.site_of[b]);
        a == b || self.site_links.contains(&(a, b)) || self.site_links.contains(&(b, a))
    }

    /// Returns the devices that the main devices reach over the paths without the failed card or
    /// site.
    fn reached(
        &self,
        paths: &[(&'a str, &'a str)],
        main_devices: &[&'a str],
        failed: &str,
    ) -> BTreeSet<&'a str> {
        let mut neighbors: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for &(a, b) in paths {
            if self.card_of[a] != failed && self.card_of[b] != failed {
                let (a, b) = (self.device(a), self.device(b));
                neighbors.entry(a).or_default().push(b);
                neighbors.entry(b).or_default().push(a);
            }
        }
        let mut reached = BTreeSet::new();
        let mut open = main_devices.to_vec();
        while let Some(device) = open.pop() {
            if self.site_of[device] != failed && reached.insert(device) {
                open.extend(neighbors.get(device).into_iter().flatten());
            }
        }
        reached
    }

    /// Returns the cables of one shortest path from the main devices to each device.
    fn single_paths(&self, main_devices: &[&'a str]) -> Vec<(&'a str, &'a str)> {
        let mut reached: BTreeSet<&str> = main_devices.iter().copied().collect();
        let mut open: VecDeque<&str> = main_devices.iter().copied().collect();
        let mut paths = Vec::new();
        while let Some(device) = open.pop_front() {
            for &(a, b) in &self.cables {
                let ends = [(a, b), (b, a)];
                let next = ends
                    .into_iter()
                    .find(|(port, _)| self.device(port) == device);
                let next = next.map(|(_, other)| self.device(other));
                if let Some(next) = next.filter(|next| reached.insert(next)) {
                    open.push_back(next);
                    paths.push((a, b));
                }
            }
        }
        paths
    }

    fn topology(&self, main_site: &str, single_path: bool) -> Result<Topology, String> {
        let main_devices = self
            .site_of
            .iter()
            .filter(|(device, site)| **site == main_site && self.roles[**device] == Role::Core);
        let main_devices: Vec<&str> = main_devices.map(|(&device, _)| device).collect();
        let paths = if single_path {
            self.single_paths(&main_devices)
        } else {
            self.cables.clone()
        };
        let mut links = BTreeSet::new();
        links.extend(paths.iter().map(|&(a, b)| (a, "path", b)));
        for &port in self.card_of.keys() {
            links.insert((self.device(port), "path", port));
        }
        for &(a, b) in &self.cables {
            for (port, other) in [(a, b), (b, a)] {
                links.insert((port, "cable", other));
                let device = self.device(port);
                for part in [port, self.card_of[port], device] {
                    links.insert((part, "carries", other));
                }
                if self.site_of[device] != self.site_of[self.device(other)] {
                    links.insert((self.site_of[device], "site_carries", other));
                }
            }
        }
        for (&device, &site) in &self.site_of {
            links.insert((site, "hosts", device));
        }
        // The failure of a card or a site is a failure of several entities on the paths.
        let connected = self.reached(&paths, &main_devices, "");
        let sites: BTreeSet<&str> = self.site_of.values().copied().collect();
        let sites = sites.into_iter().map(|site| (site, "site_isolates"));
        let cards = self.device_of.keys().map(|&card| (card, "card_isolates"));
        for (failed, kind) in sites.chain(cards) {
            let reached = self.reached(&paths, &main_devices, failed);
            let isolated = connected.difference(&reached);
            let isolated = isolated.filter(|device| self.site_of[**device] != failed);
            links.extend(isolated.map(|&device| (failed, kind, device)));
        }
        links.extend(main_devices.iter().map(|&device| (ORIGIN, "path", device)));
        let radio = self.roles.iter().filter(|(_, role)| **role == Role::Ran);
        let radio: Vec<&str> = radio.map(|(&device, _)| device).collect();
        for &a in &radio {
            for &b in radio.iter().filter(|b| **b != a && self.is_near(a, b)) {
                links.insert((a, "near", b));
                if self.site_of[a] != self.site_of[b] {
                    links.insert((self.site_of[a], "near_site", b));
                }
            }
        }
        for devices in self.services.values() {
            for &end in devices {
                if matches!(self.roles[end], Role::Access | Role::Ran) {
                    for &other in devices.iter().filter(|device| **device != end) {
                        links.insert((end, "serves", other));
                        if self.site_of[end] != self.site_of[other] {
                            links.insert((self.site_of[end], "site_serves", other));
                        }
                    }
                }
            }
        }
        links.extend(LINK_KINDS.map(|kind| (UNUSED[0], kind, UNUSED[1])));
        let mut topology = Topology::builder().undirected("path");
        for (from, kind, to) in links {
            topology = topology.link(from, kind, to);
        }
        topology
            .origin(ORIGIN)
            .build()
            .map_err(|errors| errors.to_string())
    }
}

/// Removes the given percentage of the cables. The hash of the ports determines the removed
/// cables.
fn known_cables<'a>(
    mut cables: Vec<(&'a str, &'a str)>,
    unknown_cables: usize,
) -> Vec<(&'a str, &'a str)> {
    cables.sort_by_cached_key(|(a, b)| Sha256::digest(format!("{a} {b}")).to_vec());
    let removed = cables.len() * unknown_cables / 100;
    cables.split_off(removed)
}

#[cfg(test)]
mod tests {
    use chainette::{Correlator, RuleSet};

    use super::*;
    use crate::score::{Hits, Score, incidents};

    const RULES: &str = include_str!("../rules/network.yaml");
    const START: i64 = 1_767_571_200_000;

    /// A network with two sites. `b/agg` has two paths and `b/acc` has one path over `b/agg`.
    struct Files {
        nodes: Vec<String>,
        edges: Vec<String>,
        truth: Vec<String>,
    }

    impl Files {
        fn new() -> Self {
            let mut files = Self {
                nodes: Vec::new(),
                edges: Vec::new(),
                truth: Vec::new(),
            };
            let devices = [
                ("a", "cor", "core", 2),
                ("b", "cor", "core", 2),
                ("b", "agg", "aggregation", 3),
                ("b", "acc", "access", 1),
            ];
            for (site, name, role, ports) in devices {
                let device = format!("{site}/{name}");
                let node = format!(r#"{{"label": "Device", "id": "{device}", "role": "{role}"}}"#);
                files.nodes.push(node);
                files.edge(site, "HOSTS", &device);
                files.edge(&device, "HAS_CARD", &format!("{device}/c"));
                for port in 0..ports {
                    let port = format!("{device}/c/{port}");
                    files.edge(&format!("{device}/c"), "HAS_PORT", &port);
                }
            }
            files.edge("a/cor/c/0", "CONNECTS", "b/cor/c/0");
            files.edge("a/cor/c/1", "CONNECTS", "b/agg/c/0");
            files.edge("b/cor/c/1", "CONNECTS", "b/agg/c/1");
            files.edge("b/agg/c/2", "CONNECTS", "b/acc/c/0");
            files.edge("a", "LINK", "b");
            files
        }

        fn edge(&mut self, from: &str, kind: &str, to: &str) {
            let edge = format!(r#"{{"src": "{from}", "rel": "{kind}", "dst": "{to}"}}"#);
            self.edges.push(edge);
        }

        /// Adds a fault with its alarms, which have a cause, an entity and a second.
        fn fault(&mut self, kind: &str, entity: &str, alarms: &[(&str, &str, i64)]) {
            let number = self.truth.len();
            let split = if number == 0 { "history" } else { "eval" };
            let mut ids = Vec::new();
            for (cause, resource, second) in alarms {
                let id = format!("{number}:{}", ids.len());
                let at = START + number as i64 * HOUR + second * 1000;
                self.nodes.push(format!(
                    r#"{{"label": "Alarm", "id": "{id}", "alarm_type": "communicationsAlarm",
                        "probable_cause": "{cause}", "raised_at": {at},
                        "perceived_severity": "critical",
                        "scenario": "test-{number:04}", "service_affecting": false}}"#
                ));
                self.edge(&id, "RAISED_ON", resource);
                ids.push(id);
            }
            self.truth.push(format!(
                r#"{{"alarms": {ids:?}, "fault": "{number}", "fault_type": "{kind}",
                    "resources": ["{entity}"], "split": "{split}"}}"#
            ));
        }

        fn case(&self, options: &Options) -> Case {
            let lines = |lines: &[String]| {
                let lines = lines.iter().map(|line| line.replace('\n', " "));
                lines.collect::<Vec<_>>().join("\n")
            };
            let (nodes, edges) = (lines(&self.nodes), lines(&self.edges));
            let manifest = r#"{"config": {"slot_hours": 1}, "noc_pop": "a"}"#;
            parse([&nodes, &edges, &lines(&self.truth), manifest], options).unwrap()
        }
    }

    const OPTIONS: Options = Options {
        interval: None,
        unknown_cables: 0,
        single_path: false,
        known_incidents: false,
    };

    #[test]
    fn the_paths_contain_devices_ports_and_the_failures_of_cards_and_sites() {
        let topology = Files::new().case(&OPTIONS).topology;
        let isolated = |entity: &str| {
            let cut_off = topology.cut_off_by(entity, "path");
            let devices = ["a/cor", "b/acc", "b/agg", "b/cor"];
            let devices = devices
                .into_iter()
                .filter(|device| cut_off.contains(device));
            devices.collect::<Vec<_>>()
        };
        assert_eq!(isolated("b/cor"), ["b/cor"]);
        assert_eq!(isolated("b/agg"), ["b/acc", "b/agg"]);
        assert_eq!(isolated("b/agg/c/2"), ["b/acc"]);
        assert_eq!(isolated("b/agg/c/0"), [""; 0]);
        assert_eq!(
            topology.linked("b/agg/c", "card_isolates", 1),
            ["b/acc", "b/agg"]
        );
        assert_eq!(topology.linked("b/cor/c", "card_isolates", 1), ["b/cor"]);
        assert_eq!(topology.linked("b", "site_isolates", 1), [""; 0]);
        assert_eq!(
            topology.linked("a", "site_isolates", 1),
            ["b/acc", "b/agg", "b/cor"]
        );
    }

    #[test]
    fn a_topology_with_single_paths_contains_no_redundancy() {
        let options = Options {
            single_path: true,
            ..OPTIONS
        };
        let topology = Files::new().case(&options).topology;
        assert!(topology.cut_off_by("a/cor/c/1", "path").contains(&"b/acc"));
        let topology = Files::new().case(&OPTIONS).topology;
        assert!(!topology.cut_off_by("a/cor/c/1", "path").contains(&"b/acc"));
    }

    #[test]
    fn unknown_cables_are_removed_from_the_topology_only() {
        let files = Files::new();
        let cables = |unknown_cables| {
            let case = files.case(&Options {
                unknown_cables,
                ..OPTIONS
            });
            let links = case
                .topology
                .links()
                .filter(|(kind, from, _)| *kind == "cable" && *from != UNUSED[0]);
            links.count()
        };
        assert_eq!([0, 24, 25, 50, 100].map(cables), [8, 8, 6, 4, 0]);
    }

    #[test]
    fn the_interval_changes_the_times_and_the_ids_do_not_contain_the_fault() {
        let mut files = Files::new();
        files.fault(
            "port_failure",
            "b/acc/c/0",
            &[("lossOfSignal", "b/agg/c/2", 5)],
        );
        files.fault(
            "port_failure",
            "b/acc/c/0",
            &[("lossOfSignal", "b/agg/c/2", 7)],
        );
        let times = |interval| {
            let case = files.case(&Options {
                interval,
                ..OPTIONS
            });
            let events = case.events.iter();
            let events =
                events.map(|event| (event.id().to_owned(), event.at().as_millis() - START));
            events.collect::<Vec<_>>()
        };
        let expected = |second| vec![("a00000".to_owned(), 5000), ("a00001".to_owned(), second)];
        assert_eq!(times(None), expected(3_607_000));
        assert_eq!(times(Some(20)), expected(1_207_000));
    }

    #[test]
    fn known_incidents_contain_the_alarms_that_the_dataset_assigns_to_them() {
        let mut files = Files::new();
        for second in [5, 7, 9] {
            let alarms = [("lossOfSignal", "b/agg/c/2", second)];
            files.fault("port_failure", "b/acc/c/0", &alarms);
        }
        files.edge("2:0", "PART_OF", "inc:1");
        files.edge("1:0", "PART_OF", "inc:1");
        let events = |known_incidents| {
            let case = files.case(&Options {
                known_incidents,
                ..OPTIONS
            });
            let faults = case.faults.into_iter().map(|fault| fault.events.join(" "));
            faults.collect::<Vec<_>>()
        };
        assert_eq!(events(false), ["a00000", "a00001", "a00002"]);
        assert_eq!(events(true), ["a00002 a00001", ""]);
    }

    #[test]
    fn the_rules_find_the_causes_of_simple_faults() {
        let mut files = Files::new();
        let device = [
            ("lossOfSignal", "b/cor/c/1", 0),
            ("lossOfSignal", "a/cor/c/1", 1),
            ("communicationsSubsystemFailure", "b/acc", 60),
        ];
        files.fault("device_failure", "b/agg", &device);
        let port = [
            ("lossOfSignal", "b/agg/c/2", 0),
            ("lossOfSignal", "b/acc/c/0", 1),
            ("communicationsSubsystemFailure", "b/acc", 60),
        ];
        files.fault("port_failure", "b/agg/c/2", &port);
        files.fault("config_change", "b/cor", &[]);
        let case = files.case(&OPTIONS);
        let rules = RuleSet::from_yaml(RULES).unwrap();
        let correlator = Correlator::new(rules, case.topology.clone()).unwrap();
        let as_of = Timestamp::from_millis(START + 48 * HOUR);
        let report = correlator.run(case.events.iter().cloned(), as_of).unwrap();
        let score = Score::new(&case, &incidents(&case, &report));
        let expected = Hits {
            faults: 2,
            first: 2,
            tied: 0,
            first_three: 2,
            unexplained: 0,
        };
        assert_eq!((score.all, score.without_events), (expected, 1));
        assert!((score.f1() - 1.0).abs() < 1e-9);
    }
}
