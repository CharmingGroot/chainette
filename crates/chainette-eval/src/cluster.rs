//! Reader for recordings of a Kubernetes cluster with one fault.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use chainette::{Event, Timestamp, Topology};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::case::{Case, Fault, UNUSED};

const ALERTS: &str = "alerts";
const EVENTS: &str = "k8s_events_raw.tsv";
const OBJECTS: &str = "k8s_objects_raw.tsv";
const TRUTH: &str = "ground_truth.yaml";

/// `affects` leads from an entity to the entities that depend on it, and `calls` leads from a
/// workload to the services that it uses.
const LINK_KINDS: [&str; 2] = ["affects", "calls"];
const WORKLOADS: [&str; 3] = ["Deployment", "StatefulSet", "DaemonSet"];
/// Kinds of objects that controllers derive from other objects.
const DERIVED: [&str; 5] = [
    "ControllerRevision",
    "Endpoints",
    "EndpointSlice",
    "Pod",
    "ReplicaSet",
];
/// An event is a repetition if the previous event with the same kind and entity occurred at
/// most this time before.
const REPETITION: i64 = 10 * 60_000;

#[derive(Deserialize)]
#[serde(untagged)]
enum AlertFile {
    List(Vec<Alert>),
    Response { data: AlertData },
}

#[derive(Deserialize)]
struct AlertData {
    alerts: Vec<Alert>,
}

#[derive(Deserialize)]
struct Alert {
    #[serde(rename = "activeAt")]
    active_at: String,
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Watched<T> {
    Change {
        #[serde(rename = "type")]
        change: String,
        object: T,
    },
    Object(T),
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(default)]
    name: String,
    namespace: Option<String>,
    #[serde(rename = "creationTimestamp")]
    created: Option<String>,
    #[serde(default, rename = "managedFields")]
    updates: Vec<Update>,
}

#[derive(Deserialize)]
struct Update {
    time: Option<String>,
    subresource: Option<String>,
}

#[derive(Deserialize)]
struct Object {
    kind: String,
    metadata: Metadata,
    #[serde(default)]
    spec: Value,
    #[serde(default)]
    data: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterEvent {
    #[serde(alias = "deprecatedFirstTimestamp")]
    first_timestamp: Option<String>,
    #[serde(alias = "deprecatedLastTimestamp")]
    last_timestamp: Option<String>,
    event_time: Option<String>,
    #[serde(alias = "regarding")]
    involved_object: Reference,
    #[serde(default)]
    reason: String,
    #[serde(default, alias = "note")]
    message: String,
    #[serde(default, rename = "type")]
    severity: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    #[serde(default)]
    api_version: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    namespace: String,
}

#[derive(Deserialize)]
struct Truth {
    #[serde(default)]
    groups: Vec<TruthGroup>,
    spec: Option<Box<Truth>>,
}

#[derive(Deserialize)]
struct TruthGroup {
    kind: String,
    name: Option<String>,
    #[serde(default)]
    filter: Vec<String>,
    namespace: Option<String>,
    #[serde(default)]
    root_cause: bool,
}

/// Returns the files of a recording.
pub fn files(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let alerts = directory.join(ALERTS);
    let entries = fs::read_dir(&alerts).and_then(Iterator::collect::<Result<Vec<_>, _>>);
    let entries = entries.map_err(|error| format!("{}: {error}", alerts.display()))?;
    let mut files: Vec<PathBuf> = entries.iter().map(|entry| entry.path()).collect();
    files.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "json")
    });
    files.sort();
    files.extend([EVENTS, OBJECTS, TRUTH].map(|name| directory.join(name)));
    Ok(files)
}

pub fn read(directory: &Path) -> Result<Case, String> {
    let mut texts = Vec::new();
    for path in files(directory)? {
        let text = fs::read_to_string(&path);
        texts.push(text.map_err(|error| format!("{}: {error}", path.display()))?);
    }
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let (alerts, others) = texts.split_at(texts.len() - 3);
    parse(alerts, [others[0], others[1], others[2]])
}

fn parse(alerts: &[&str], [events, objects, truth]: [&str; 3]) -> Result<Case, String> {
    let mut all = Vec::new();
    for text in alerts {
        let file = serde_json::from_str(text).map_err(|error| format!("{ALERTS}: {error}"))?;
        all.extend(match file {
            AlertFile::List(alerts) => alerts,
            AlertFile::Response { data } => data.alerts,
        });
    }
    // Some files contain an alert with a repeated key. The alerts are not used.
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::options::DuplicateKeyPolicy::LastWins,
    };
    let truth = serde_saphyr::from_str_with_options(truth, options);
    let truth: Truth = truth.map_err(|error| format!("{TRUTH}: {error}"))?;
    let truth = truth.spec.map_or(truth.groups, |spec| spec.groups);
    let mut cluster = Cluster::new(&all, &rows(OBJECTS, objects)?)?;
    cluster.add_events(&rows(EVENTS, events)?)?;
    cluster.add_alerts(&all)?;
    cluster.case(&truth)
}

/// Returns the recording time and the object of each row.
fn rows<T: DeserializeOwned>(name: &str, text: &str) -> Result<Vec<(Timestamp, T)>, String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split('\t').collect();
    let column = |title| {
        let position = header.iter().position(|other| *other == title);
        position.ok_or_else(|| format!("{name}: the column `{title}` is missing"))
    };
    let (time, body) = (column("Timestamp")?, column("Body")?);
    let mut rows = Vec::new();
    for (number, line) in (2..).zip(lines) {
        let error = |text: String| format!("{name}:{number}: {text}");
        let fields: Vec<&str> = line.split('\t').collect();
        let field = |column: usize| fields.get(column).copied().unwrap_or_default();
        let at = timestamp(&format!("{}Z", field(time).replace(' ', "T"))).map_err(error)?;
        let body = field(body);
        let quoted = body
            .strip_prefix('"')
            .and_then(|body| body.strip_suffix('"'));
        let body = quoted.map_or_else(|| body.to_owned(), |body| body.replace("\"\"", "\""));
        match serde_json::from_str(&body).map_err(|found| error(found.to_string()))? {
            Watched::Change { change, .. } if change == "DELETED" => {}
            Watched::Change { object, .. } | Watched::Object(object) => rows.push((at, object)),
        }
    }
    rows.sort_by_key(|(at, _)| *at);
    Ok(rows)
}

fn timestamp(text: &str) -> Result<Timestamp, String> {
    text.parse().map_err(|error| format!("`{text}`: {error}"))
}

/// The objects of the application and the events that refer to them. The objects of a namespace
/// with the same name, such as a deployment and its service, are one entity.
struct Cluster {
    /// The start of the recording. The objects are unknown before this time.
    start: Timestamp,
    /// The labels of the pods for each workload.
    workloads: BTreeMap<String, BTreeMap<String, String>>,
    entities: BTreeSet<String>,
    links: BTreeSet<(String, &'static str, String)>,
    events: BTreeSet<(Timestamp, String, &'static str)>,
}

impl Cluster {
    fn new(alerts: &[Alert], objects: &[(Timestamp, Object)]) -> Result<Self, String> {
        let namespaces: BTreeSet<&str> = alerts
            .iter()
            .filter(|alert| alert.labels.contains_key("service_name"))
            .filter_map(|alert| alert.labels.get("namespace"))
            .map(String::as_str)
            .collect();
        let start = objects.first().map(|(at, _)| *at);
        let mut cluster = Self {
            start: start.ok_or_else(|| format!("{OBJECTS}: the file contains no objects"))?,
            workloads: BTreeMap::new(),
            entities: BTreeSet::new(),
            links: BTreeSet::new(),
            events: BTreeSet::new(),
        };
        let objects: Vec<(&str, Timestamp, &Object)> = objects
            .iter()
            .filter(|(_, object)| !DERIVED.contains(&object.kind.as_str()))
            .filter_map(|(at, object)| {
                let namespace = object.metadata.namespace.as_deref()?;
                let is_application = namespaces.contains(namespace);
                let has_content = !(object.spec.is_null() && object.data.is_null());
                (is_application && has_content).then_some((namespace, *at, object))
            })
            .collect();
        for (namespace, _, object) in &objects {
            let entity = format!("{namespace}/{}", object.metadata.name);
            if WORKLOADS.contains(&object.kind.as_str()) {
                let labels = labels(&object.spec["template"]["metadata"]["labels"]);
                cluster.workloads.insert(entity.clone(), labels);
            }
            cluster.entities.insert(entity);
        }
        let mut previous: BTreeMap<(&str, &str, &str), &Object> = BTreeMap::new();
        for (namespace, at, object) in objects {
            cluster.add_links(namespace, object);
            let key = (namespace, object.kind.as_str(), &*object.metadata.name);
            let changed = match previous.insert(key, object) {
                Some(other) if other.spec == object.spec && other.data == object.data => continue,
                Some(_) => updated_at(object)?.unwrap_or(at),
                None => match &object.metadata.created {
                    Some(created) => timestamp(created)?,
                    None => continue,
                },
            };
            cluster.add_event(changed, format!("{namespace}/{}", key.2), "changed");
        }
        Ok(cluster)
    }

    /// Adds the links between an object and the entities to which its content refers.
    fn add_links(&mut self, namespace: &str, object: &Object) {
        let entity = format!("{namespace}/{}", object.metadata.name);
        if WORKLOADS.contains(&object.kind.as_str()) {
            let mut names = BTreeSet::new();
            references(&object.spec["template"]["spec"], &mut names);
            for name in names {
                let used = format!("{namespace}/{name}");
                if self.entities.contains(&used) {
                    self.link(&used, "affects", &entity);
                    self.link(&entity, "calls", &used);
                }
            }
            return;
        }
        let spec = &object.spec;
        let selected = match object.kind.as_str() {
            "Service" if spec["selector"].is_object() => labels(&spec["selector"]),
            "NetworkPolicy" => labels(&spec["podSelector"]["matchLabels"]),
            "LimitRange" | "ResourceQuota" => BTreeMap::new(),
            "HorizontalPodAutoscaler" => {
                if let Some(name) = spec["scaleTargetRef"]["name"].as_str() {
                    self.link(&entity, "affects", &format!("{namespace}/{name}"));
                }
                return;
            }
            _ => return,
        };
        let workloads = self.workloads.iter().filter(|(workload, labels)| {
            let is_selected = selected
                .iter()
                .all(|(name, value)| labels.get(name) == Some(value));
            namespace_of(workload) == namespace && is_selected
        });
        let workloads: Vec<String> = workloads.map(|(workload, _)| workload.clone()).collect();
        for workload in workloads {
            if object.kind == "Service" {
                self.link(&workload, "affects", &entity);
                self.link(&entity, "calls", &workload);
            } else {
                self.link(&entity, "affects", &workload);
            }
        }
    }

    /// Adds a link. Objects with the same name are one entity, which has no link to itself.
    fn link(&mut self, from: &str, kind: &'static str, to: &str) {
        if from != to {
            self.links.insert((from.to_owned(), kind, to.to_owned()));
        }
    }

    fn add_event(&mut self, at: Timestamp, entity: String, kind: &'static str) {
        if at >= self.start {
            self.entities.insert(entity.clone());
            self.events.insert((at, entity, kind));
        }
    }

    /// Returns the workload to which an object belongs. The name of a pod or of a replica set
    /// starts with the name of its workload.
    fn workload(&self, namespace: &str, name: &str) -> Option<&str> {
        let object = format!("{namespace}/{name}");
        let workloads = self.workloads.keys().filter(|workload| {
            let rest = object.strip_prefix(workload.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        });
        workloads
            .max_by_key(|workload| workload.len())
            .map(String::as_str)
    }

    fn add_events(&mut self, events: &[(Timestamp, ClusterEvent)]) -> Result<(), String> {
        let schedules: BTreeSet<&str> = events
            .iter()
            .filter(|(_, event)| event.involved_object.kind == "Schedule")
            .map(|(_, event)| event.involved_object.name.as_str())
            .collect();
        for (at, event) in events {
            let object = &event.involved_object;
            let times = [
                &event.first_timestamp,
                &event.event_time,
                &event.last_timestamp,
            ];
            let mut times = times.into_iter().flatten().filter(|text| !text.is_empty());
            let at = times.next().map_or(Ok(*at), |text| timestamp(text))?;
            if object.api_version.starts_with("chaos-mesh.org/") && event.reason == "Applied" {
                // A schedule creates one object for each repetition of the fault.
                let name = object.name.rsplit_once('-').map(|(name, _)| name);
                let name = name.filter(|name| schedules.contains(name));
                let entity = format!("{}/{}", object.namespace, name.unwrap_or(&object.name));
                let target = event.message.rsplit(' ').next().unwrap_or_default();
                let target = target.split_once('/');
                let target = target.and_then(|(namespace, pod)| self.workload(namespace, pod));
                if let Some(target) = target.map(str::to_owned) {
                    self.link(&entity, "affects", &target);
                }
                self.add_event(at, entity, "injected");
            } else if event.severity == "Warning"
                && let Some(workload) = self.workload(&object.namespace, &object.name)
            {
                self.add_event(at, workload.to_owned(), "failed");
            }
        }
        Ok(())
    }

    fn add_alerts(&mut self, alerts: &[Alert]) -> Result<(), String> {
        for Alert { active_at, labels } in alerts {
            let at = timestamp(active_at)?;
            let label = |name: &str| labels.get(name).map(String::as_str);
            let names = [
                "deployment",
                "statefulset",
                "daemonset",
                "service_name",
                "pod",
            ];
            let name = names.iter().find_map(|name| label(name));
            let Some((namespace, name)) = label("namespace").zip(name) else {
                continue;
            };
            let kind = kind(label("alertname").unwrap_or_default());
            if let Some((workload, kind)) = self.workload(namespace, name).zip(kind) {
                self.add_event(at, workload.to_owned(), kind);
            }
        }
        Ok(())
    }

    fn case(self, truth: &[TruthGroup]) -> Result<Case, String> {
        let mut last = BTreeMap::new();
        let mut events = Vec::new();
        for (at, entity, kind) in &self.events {
            let previous = last.insert((entity, kind), at.as_millis());
            if previous.is_none_or(|previous| at.as_millis() - previous > REPETITION) {
                let id = format!("e{:04}", events.len());
                events.push(Event::new(id, *kind, entity.as_str(), *at));
            }
        }
        let locations = |is_included: fn(&TruthGroup) -> bool| -> BTreeSet<String> {
            let groups = truth.iter().filter(|group| is_included(group));
            let entities = groups.flat_map(|group| {
                let entities = self.entities.iter();
                entities.filter(|entity| group.contains(entity))
            });
            entities.cloned().collect()
        };
        // The known cause contains no events. The events of all affected entities are used.
        let affected = locations(|_| true);
        let cause = truth.iter().find(|group| group.root_cause);
        let fault = Fault {
            kind: cause.map_or("unknown", |group| &group.kind).to_owned(),
            events: events
                .iter()
                .filter(|event| affected.contains(event.entity()))
                .map(|event| event.id().to_owned())
                .collect(),
            locations: locations(|group| group.root_cause),
        };
        let mut topology = Topology::builder();
        for (from, kind, to) in &self.links {
            topology = topology.link(from.as_str(), *kind, to.as_str());
        }
        for kind in LINK_KINDS {
            topology = topology.link(UNUSED[0], kind, UNUSED[1]);
        }
        let topology = topology.build().map_err(|errors| errors.to_string())?;
        Ok(Case {
            topology,
            events,
            faults: vec![fault],
            locations: BTreeMap::new(),
        })
    }
}

impl TruthGroup {
    /// Returns whether the name or a pattern of the group describes the entity. The patterns are
    /// regular expressions for the names of the objects, such as `checkout\b` or `checkout-.*`.
    fn contains(&self, entity: &str) -> bool {
        let (namespace, name) = entity.split_once('/').unwrap_or_default();
        let is_same = self.namespace.as_deref().is_none_or(|own| own == namespace);
        let is_named = self.name.as_deref() == Some(name);
        let is_included = is_named
            || self.filter.iter().any(|filter| {
                let pattern = filter.trim_start_matches('^').trim_end_matches('$');
                let end = ["\\b", "-.*", ".*"].into_iter();
                let pattern = end
                    .filter_map(|end| pattern.strip_suffix(end))
                    .next()
                    .unwrap_or(pattern);
                match pattern.strip_prefix(".*") {
                    Some(part) => name.contains(part),
                    None => name == pattern,
                }
            });
        is_same && is_included
    }
}

/// Returns the kind of an event for the name of an alert, or `None` if the alert only controls
/// the notifications.
fn kind(alert: &str) -> Option<&'static str> {
    let failed = ["KubeContainer", "KubeDeployment", "KubePod", "KubeStateful"];
    match alert {
        "InfoInhibitor" | "Watchdog" => None,
        "RequestErrorRate" => Some("errors"),
        "RequestLatency" => Some("slow"),
        "NoRequestsDetected" => Some("no_requests"),
        _ if failed.iter().any(|start| alert.starts_with(start)) => Some("failed"),
        _ => Some("symptom"),
    }
}

/// Returns the time of the last change that is not a change of the status.
fn updated_at(object: &Object) -> Result<Option<Timestamp>, String> {
    let updates = object.metadata.updates.iter();
    let updates = updates.filter(|update| update.subresource.is_none());
    let times = updates.filter_map(|update| update.time.as_deref());
    let times: Result<Vec<Timestamp>, String> = times.map(timestamp).collect();
    Ok(times?.into_iter().max())
}

fn labels(value: &Value) -> BTreeMap<String, String> {
    let labels = value.as_object().into_iter().flatten();
    let labels =
        labels.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())));
    labels.collect()
}

/// Adds the names in the environment variables and the names of the configuration objects.
fn references(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| references(value, names)),
        Value::Object(fields) => {
            for (key, value) in fields {
                match key.as_str() {
                    "env" => {
                        let variables = value.as_array().into_iter().flatten();
                        for text in variables.filter_map(|variable| variable["value"].as_str()) {
                            let is_part = |c: char| c.is_ascii_alphanumeric() || c == '-';
                            let parts = text.split(|c| !is_part(c));
                            names.extend(parts.map(str::to_owned));
                        }
                    }
                    "configMap" | "configMapKeyRef" | "configMapRef" | "secretKeyRef"
                    | "secretRef" => {
                        names.extend(value["name"].as_str().map(str::to_owned));
                    }
                    _ => {}
                }
                references(value, names);
            }
        }
        _ => {}
    }
}

fn namespace_of(entity: &str) -> &str {
    entity
        .split_once('/')
        .map_or(entity, |(namespace, _)| namespace)
}

#[cfg(test)]
mod tests {
    use chainette::{Cause, Correlator, Report, RuleSet};
    use serde_json::json;

    use super::*;
    use crate::score::{Score, incidents};

    const RULES: &str = include_str!("../rules/cluster.yaml");

    fn time(minute: i64) -> String {
        let start: Timestamp = "2026-01-05T10:00:00Z".parse().unwrap();
        Timestamp::from_millis(start.as_millis() + minute * 60_000).to_string()
    }

    fn table(rows: &[(i64, Value)]) -> String {
        let rows = rows.iter().map(|(minute, body)| {
            let at = time(*minute).replace('T', " ").replace('Z', "");
            let body = body.to_string().replace('"', "\"\"");
            format!("{at}\t\t\"{body}\"\n")
        });
        format!("Timestamp\tTraceId\tBody\n{}", rows.collect::<String>())
    }

    fn alert(minute: i64, name: &str, labels: Value) -> Value {
        let mut alert = json!({ "activeAt": time(minute), "labels": labels });
        alert["labels"]["alertname"] = name.into();
        alert["labels"]["namespace"] = "shop".into();
        alert
    }

    fn requests(minute: i64, name: &str, service: &str) -> Value {
        alert(minute, name, json!({ "service_name": service }))
    }

    fn object(kind: &str, name: &str, spec: Value) -> Value {
        json!({
            "kind": kind,
            "metadata": { "name": name, "namespace": "shop", "creationTimestamp": time(-60) },
            "spec": spec,
        })
    }

    fn deployment(name: &str, uses: &[&str]) -> Value {
        let env = uses
            .iter()
            .map(|name| json!({ "name": "ADDRESS", "value": format!("http://{name}:8080") }));
        let env: Vec<Value> = env.collect();
        let spec = json!({ "template": {
            "metadata": { "labels": { "app": name } },
            "spec": { "containers": [{ "env": env }] },
        } });
        object("Deployment", name, spec)
    }

    /// `web` uses `web-cart`, and `web-cart` uses `stock`.
    fn shop() -> Vec<(i64, Value)> {
        vec![
            (0, deployment("web", &["web-cart", "unknown"])),
            (0, deployment("web-cart", &["stock"])),
            (0, deployment("stock", &["stock"])),
        ]
    }

    fn event(minute: i64, change: &str, object: Value, fields: Value) -> (i64, Value) {
        let mut event = json!({ "deprecatedFirstTimestamp": time(minute), "regarding": object });
        for (name, value) in fields.as_object().unwrap() {
            event[name] = value.clone();
        }
        (minute, json!({ "type": change, "object": event }))
    }

    fn case(alerts: &[Value], events: &[(i64, Value)], objects: &[(i64, Value)]) -> Case {
        let truth = "groups:\n  - { kind: Deployment, namespace: shop, root_cause: true, filter: ['stock-.*'] }\n  - { kind: Service, namespace: shop, filter: ['web\\b'] }";
        let alerts = json!(alerts).to_string();
        parse(&[&alerts], [&table(events), &table(objects), truth]).unwrap()
    }

    fn found(case: &Case) -> Vec<(i64, &str, &str)> {
        let start: Timestamp = time(0).parse().unwrap();
        let minute = |event: &Event| (event.at().as_millis() - start.as_millis()) / 60_000;
        let events = case.events.iter();
        let events = events.map(|event| (minute(event), event.kind(), event.entity()));
        events.collect()
    }

    fn links(case: &Case) -> Vec<(&str, &str)> {
        let links = case.topology.links();
        let links = links.filter(|(kind, from, _)| *kind == "affects" && *from != UNUSED[0]);
        links.map(|(_, from, to)| (from, to)).collect()
    }

    fn report(case: &Case) -> Report {
        let rules = RuleSet::from_yaml(RULES).unwrap();
        let correlator = Correlator::new(rules, case.topology.clone()).unwrap();
        let as_of = time(600).parse().unwrap();
        correlator.run(case.events.iter().cloned(), as_of).unwrap()
    }

    fn score(case: &Case) -> Score {
        Score::new(case, &incidents(case, &report(case)))
    }

    #[test]
    fn a_change_explains_the_errors_of_the_callers() {
        let mut objects = shop();
        objects.push((5, deployment("web", &["web-cart", "unknown"])));
        let mut changed = deployment("stock", &["stock"]);
        changed["spec"]["replicas"] = 0.into();
        changed["metadata"]["managedFields"] = json!([
            { "time": time(-60) },
            { "time": time(11) },
            { "time": time(14), "subresource": "status" },
        ]);
        objects.extend([(15, changed.clone()), (20, changed)]);
        let alerts = [
            requests(2, "RequestErrorRate", "web"),
            requests(13, "RequestErrorRate", "web-cart"),
            requests(14, "NoRequestsDetected", "stock"),
            requests(24, "RequestErrorRate", "web"),
        ];
        let case = case(&alerts, &[], &objects);
        let expected = [
            (2, "errors", "shop/web"),
            (11, "changed", "shop/stock"),
            (13, "errors", "shop/web-cart"),
            (14, "no_requests", "shop/stock"),
            (24, "errors", "shop/web"),
        ];
        assert_eq!(found(&case), expected);
        let expected = [
            ("shop/stock", "shop/web-cart"),
            ("shop/web-cart", "shop/web"),
        ];
        assert_eq!(links(&case), expected);
        assert_eq!(case.faults[0].kind, "Deployment");
        assert_eq!(
            case.faults[0].locations,
            BTreeSet::from(["shop/stock".to_owned()])
        );
        assert_eq!(case.faults[0].events, ["e0000", "e0001", "e0003", "e0004"]);
        let hits = score(&case).all;
        assert_eq!((hits.faults, hits.first, hits.unexplained), (1, 1, 0));
    }

    #[test]
    fn a_changed_configuration_is_the_cause_of_a_changed_workload() {
        let settings = |value: &str| {
            let mut object = object("ConfigMap", "settings", Value::Null);
            object["data"] = json!({ "limit": value });
            object
        };
        let workload = |replicas: u32| {
            let mut object = deployment("web-cart", &["stock"]);
            object["spec"]["replicas"] = replicas.into();
            object["spec"]["template"]["spec"]["volumes"] =
                json!([{ "configMap": { "name": "settings" } }]);
            object
        };
        let objects = [
            (0, deployment("web", &["web-cart"])),
            (0, settings("1")),
            (0, workload(1)),
            (11, settings("2")),
            (11, workload(2)),
        ];
        let alerts = [
            requests(13, "RequestErrorRate", "web-cart"),
            requests(13, "RequestErrorRate", "web"),
        ];
        let with_errors = report(&case(&alerts, &[], &objects));
        let [incident] = with_errors.incidents() else {
            panic!("{:?}", with_errors.incidents());
        };
        let selected: Vec<&str> = incident.selected().iter().map(Cause::entity).collect();
        assert_eq!(selected, ["shop/settings"]);
        assert_eq!(incident.events().len(), 3);

        let earlier = [requests(2, "RequestErrorRate", "web")];
        let without_effect = report(&case(&earlier, &[], &objects));
        assert_eq!(without_effect.incidents().len(), 0);
        assert_eq!(without_effect.unexplained().len(), 3);
    }

    #[test]
    fn repetitions_and_earlier_events_are_removed() {
        let alerts = [
            requests(-5, "RequestLatency", "stock"),
            requests(1, "RequestLatency", "web"),
            requests(11, "RequestLatency", "web"),
            requests(21, "RequestLatency", "web"),
            requests(32, "RequestLatency", "web"),
            requests(3, "InfoInhibitor", "web"),
            alert(
                4,
                "KubePodNotReady",
                json!({ "pod": "web-cart-5dcc-8rt79" }),
            ),
            alert(
                5,
                "KubeDeploymentReplicasMismatch",
                json!({ "deployment": "stock", "pod": "exporter-7c5f-kjxrc" }),
            ),
            alert(6, "CPUThrottlingHigh", json!({ "pod": "web-675f-n4sbv" })),
            alert(7, "PendingPodsDetected", json!({})),
            alert(8, "KubePodNotReady", json!({ "pod": "webhook-1" })),
        ];
        let expected = [
            (1, "slow", "shop/web"),
            (4, "failed", "shop/web-cart"),
            (5, "failed", "shop/stock"),
            (6, "symptom", "shop/web"),
            (32, "slow", "shop/web"),
        ];
        assert_eq!(found(&case(&alerts, &[], &shop())), expected);
    }

    #[test]
    fn an_injected_fault_affects_its_targets() {
        let schedule = json!({ "kind": "Schedule", "namespace": "chaos", "name": "delay" });
        let chaos = |name: &str| {
            let version = "chaos-mesh.org/v1alpha1";
            json!({ "apiVersion": version, "kind": "PodChaos", "namespace": "chaos", "name": name })
        };
        let applied =
            |target| json!({ "reason": "Applied", "note": format!("Applied for {target}") });
        let pod = |name| json!({ "kind": "Pod", "namespace": "shop", "name": name });
        let events = [
            event(5, "ADDED", schedule, json!({ "reason": "Spawned" })),
            event(6, "DELETED", chaos("delay-abc"), applied("shop/web-1-a")),
            event(7, "ADDED", chaos("delay-abd"), applied("shop/stock-1-a")),
            event(
                8,
                "ADDED",
                chaos("delay-abe"),
                json!({ "reason": "Applied", "note": "" }),
            ),
            event(9, "ADDED", chaos("single-run"), applied("shop/unknown-1")),
            event(
                10,
                "ADDED",
                pod("web-cart-1-a"),
                json!({ "type": "Warning" }),
            ),
            event(11, "ADDED", pod("web-1-a"), json!({ "type": "Normal" })),
        ];
        let alerts = [requests(1, "RequestLatency", "web")];
        let case = case(&alerts, &events, &shop());
        let expected = [
            (1, "slow", "shop/web"),
            (7, "injected", "chaos/delay"),
            (9, "injected", "chaos/single-run"),
            (10, "failed", "shop/web-cart"),
        ];
        assert_eq!(found(&case), expected);
        assert_eq!(links(&case)[0], ("chaos/delay", "shop/stock"));
        assert_eq!(links(&case).len(), 3);
    }

    #[test]
    fn objects_affect_the_workloads_that_they_select() {
        let mut objects = shop();
        let policy = |labels: Value| json!({ "podSelector": { "matchLabels": labels } });
        let scaler = json!({ "scaleTargetRef": { "name": "stock" } });
        objects.extend([
            (
                0,
                object(
                    "Service",
                    "store",
                    json!({ "selector": { "app": "stock" } }),
                ),
            ),
            (0, object("Service", "external", json!({}))),
            (
                0,
                object("NetworkPolicy", "deny", policy(json!({ "app": "web" }))),
            ),
            (
                0,
                object("HorizontalPodAutoscaler", "scaler", scaler.clone()),
            ),
            (0, object("ResourceQuota", "quota", json!({ "hard": {} }))),
        ]);
        objects.push((0, object("HorizontalPodAutoscaler", "stock", scaler)));
        objects.push((0, object("ResourceQuota", "web", json!({ "hard": {} }))));
        let mut created = object("NetworkPolicy", "new", policy(json!({ "app": "none" })));
        created["metadata"]["creationTimestamp"] = time(7).into();
        objects.push((10, created));
        let case = case(&[requests(1, "RequestLatency", "web")], &[], &objects);
        let expected = [
            ("shop/deny", "shop/web"),
            ("shop/quota", "shop/stock"),
            ("shop/quota", "shop/web"),
            ("shop/quota", "shop/web-cart"),
            ("shop/scaler", "shop/stock"),
            ("shop/stock", "shop/store"),
            ("shop/stock", "shop/web-cart"),
            ("shop/web", "shop/stock"),
            ("shop/web", "shop/web-cart"),
            ("shop/web-cart", "shop/web"),
        ];
        assert_eq!(links(&case), expected);
        assert_eq!(found(&case)[1], (7, "changed", "shop/new"));
    }

    #[test]
    fn the_patterns_of_the_known_cause_select_entities() {
        let contains = |filter: &str, entity: &str| {
            let group = TruthGroup {
                kind: "Pod".to_owned(),
                name: Some("named".to_owned()),
                filter: vec![filter.to_owned()],
                namespace: Some("shop".to_owned()),
                root_cause: true,
            };
            group.contains(entity)
        };
        for filter in ["web", "web\\b", "web-.*", "^web$", "web.*"] {
            assert!(contains(filter, "shop/web"), "{filter}");
            assert!(!contains(filter, "shop/web-cart"), "{filter}");
            assert!(!contains(filter, "other/web"), "{filter}");
        }
        assert!(contains(".*cart-.*", "shop/web-cart"));
        assert!(contains(".*cart", "shop/web-cart-delay"));
        assert!(!contains(".*cart-.*", "shop/web"));
        assert!(contains("web", "shop/named"));
        assert!(!contains("web", "other/named"));
    }

    #[test]
    fn both_formats_of_the_alerts_and_of_the_known_cause_are_read() {
        let alerts = json!([requests(1, "RequestLatency", "web")]);
        let response = json!({ "data": { "alerts": [requests(2, "RequestErrorRate", "web")] } });
        let truth = "spec:\n  alerts: [{ id: a, id: b }]\n  groups:\n    - { kind: Service, filter: [web], root_cause: true }";
        let texts = [&*alerts.to_string(), &*response.to_string()];
        let case = parse(&texts, [&table(&[]), &table(&shop()), truth]).unwrap();
        assert_eq!(found(&case).len(), 2);
        assert_eq!(
            case.faults[0].locations,
            BTreeSet::from(["shop/web".to_owned()])
        );
        let error = |objects: &str| parse(&[], [&table(&[]), objects, truth]).err().unwrap();
        let expected = "k8s_objects_raw.tsv: the column `Body` is missing";
        assert_eq!(error("Timestamp\tOther\n"), expected);
        let row = "2026-01-05 10:00:00\t\t{\n";
        let text = error(&format!("Timestamp\tTraceId\tBody\n{row}"));
        assert!(text.starts_with("k8s_objects_raw.tsv:2: "), "{text}");
        let expected = "k8s_objects_raw.tsv: the file contains no objects";
        assert_eq!(error("Timestamp\tBody\n"), expected);
    }
}
