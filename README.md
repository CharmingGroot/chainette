<div align="center">

<img src="https://raw.githubusercontent.com/CharmingGroot/chainette/main/docs/images/icon.png" width="128" height="128" alt="">

# chainette

**Correlate classified events into incidents and rank their likely root causes.**

<img src="https://raw.githubusercontent.com/CharmingGroot/chainette/main/docs/images/incident.gif" width="720" alt="Five events arrive from a small network. Two tills and a printer are offline. The switch that connects them sent no event and is shown as the likely cause. A payment failure belongs to the same incident. An event about a full disk is not related.">

</div>

chainette is a Rust library for event correlation. The input consists of:

- events with a kind, an entity and a time
- entities and the links between them
- rules that define relations, time limits and the required number of events

An entity can be a server, a machine, an account or a payment provider. Event
kinds, link kinds and entity names are defined by the user.

The output contains incidents with their likely causes, findings such as
repeated or missing events, the entities affected by a failure of a cause, and the rules
and paths that led to each result. A
cause can be an entity without an event, such as a switch without power.

The result is deterministic: the same events, topology and rules produce the same
output. chainette does not use language models or trained models.

## Status

Version 0.x. The library and the command line apply rules and return incidents,
causes and findings, as shown in the [examples](https://github.com/CharmingGroot/chainette/tree/main/examples). A minor release may
change the public API and the file formats. Each change is listed in the
[changelog](https://github.com/CharmingGroot/chainette/blob/main/CHANGELOG.md).

- [docs/INDEX.md](https://github.com/CharmingGroot/chainette/blob/main/docs/INDEX.md): index of all operations with an example and the first version
- [docs/RULES.md](https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md): reference for rule and topology files
- [docs/CLI.md](https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md): reference for the command line and the event files
- [docs/SERVER.md](https://github.com/CharmingGroot/chainette/blob/main/docs/SERVER.md): reference for the HTTP service, which applications in other languages can use
- [docs/EVALUATION.md](https://github.com/CharmingGroot/chainette/blob/main/docs/EVALUATION.md): share of correct causes for datasets with known causes
- [docs/PERFORMANCE.md](https://github.com/CharmingGroot/chainette/blob/main/docs/PERFORMANCE.md): time and memory for up to 373,000 events and 6,000 rules
- [docs/PLAN.md](https://github.com/CharmingGroot/chainette/blob/main/docs/PLAN.md): scope and next steps

## Evaluation

The rules for three domains were applied to datasets with known causes. The data with which the rules
were written are not included. The table shows how often the first cause is correct, compared with
selecting the entity of the first event.

| Dataset | Rules | First event |
|---|---|---|
| faults in synthetic networks | 1,777 of 2,032 (87.5%) | 718 of 2,032 (35.3%) |
| recorded faults in a Kubernetes cluster | 13 of 28 (46.4%) | 21 of 28 (75.0%) |
| recorded faults in applications, first evaluation | 155 of 197 (78.7%) | 138 of 197 (70.1%) |
| recorded faults in applications, second evaluation | 390 of 456 (85.5%) | 326 of 456 (71.5%) |
| recorded faults in applications, third evaluation | 865 of 992 (87.2%) | 716 of 992 (72.2%) |
| recorded faults in applications, fourth evaluation | 120 of 147 (81.6%) | 89 of 147 (60.5%) |

- All faults were created on purpose in test environments or by a generator. The result for another
  system depends on its rules, events and topology.
- The rules for applications were changed between the evaluations, and each evaluation uses other
  recordings. In the third and the fourth one, the time of the fault is not used to select the
  incident. The third one contains only one application. For its pairs of service and fault that were
  not used for writing the rules, 81.6% of the causes are correct.
- For delayed requests and faults of the network in the third evaluation, selecting the service whose
  changes have the largest total weight is correct more often than the rules.
- The fourth evaluation contains two applications that were not used for writing the rules. Two of its
  three thresholds are not reached. Its difference to the first event depends on 37 similar
  recordings. Without them, the rules are correct for 90 of 110 recordings and the first event for 89.
  For the smaller application, the rules are correct for 9 of 25 recordings and the first event for 14.

Rules for a fourth domain were applied to synthetic records of orders, invoices and payments. They
assign all 439 cases correctly. The published rules of the dataset are correct for 373 cases, and a
trained model for 419. The generator of this dataset creates each cause in only one way, so that the
result shows which comparisons the rules can express, but not their accuracy for real records.

[docs/EVALUATION.md](https://github.com/CharmingGroot/chainette/blob/main/docs/EVALUATION.md) contains
the sources and licenses of the datasets, the thresholds, the incorrect results and the limits.

## Processing time

Synthetic orders pass through several steps, and in each step one of several branches applies. Each
branch is a rule that uses the result of the previous step. The chart shows the time on an Apple M4,
including reading the files and writing the report. In each part, only one number increases:

![Processing time by number of steps, branches and orders](https://raw.githubusercontent.com/CharmingGroot/chainette/main/docs/images/processing-time.svg)

| Steps | Branches per step | Rules | Orders | Events | 1 thread | 10 threads | Peak memory with 10 threads |
|---|---|---|---|---|---|---|---|
| 80 | 20 | 1,600 | 1,000 | 224,044 | 6.3 s | 3.2 s | 580 MB |
| 6 | 500 | 3,000 | 1,000 | 20,941 | 6.1 s | 2.5 s | 161 MB |
| 6 | 20 | 120 | 20,000 | 372,910 | 14.7 s | 5.1 s | 1,356 MB |
| 20 | 100 | 2,000 | 2,000 | 141,153 | 10.5 s | 3.6 s | 360 MB |
| 30 | 200 | 6,000 | 1,000 | 102,721 | 13.6 s | 5.0 s | 362 MB |

- In all cases, each order has the expected branch in each step. A separate calculation without the
  rules determines the expected branches.
- The data and the rules were created for this test. It shows the possible size of an evaluation, but not
  the accuracy of rules for real records.
- The result is identical for each number of threads.

[docs/PERFORMANCE.md](https://github.com/CharmingGroot/chainette/blob/main/docs/PERFORMANCE.md)
contains all values, other workloads and the commands that repeat the test.

## Library

```sh
cargo add chainette --features yaml
```

```rust
use chainette::{Correlator, Event, RuleSet, Timestamp, Topology};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rules = RuleSet::from_yaml(
        "
rules:
  - id: overload-slows-users
    events:
      - { as: overload, kind: cpu_high }
      - { as: slow, kind: slow_response, count: { gte: 1 } }
    relate: [{ linked: uses, from: slow, to: overload }]
    time: [{ from: overload, to: slow, max: 10m }]
    cause: overload
",
    )?;
    let topology = Topology::from_yaml("links: [[web, uses, db]]")?;
    let events = [
        Event::new("e1", "cpu_high", "db", "2026-01-05T10:00:00Z".parse()?),
        Event::new("e2", "slow_response", "web", "2026-01-05T10:03:00Z".parse()?),
    ];
    let as_of: Timestamp = "2026-01-05T11:00:00Z".parse()?;
    let report = Correlator::new(rules, topology)?.run(events, as_of)?;
    assert_eq!(report.incidents()[0].causes()[0].id(), "e1");
    Ok(())
}
```

The feature `yaml` reads rules and topologies from YAML. The feature `json` reads events from
JSON Lines with `EventFile::from_json`, in the
[format](https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#events) of the
command. Without features, the library has no dependencies, and rules are created with
`Rule::new`.

An application can run the rules periodically. It creates the `Correlator` once
and passes the recent events to each run:

```rust
use std::time::SystemTime;

use chainette::{Correlator, Errors, Event, EventError, Report, TimeSpan, Timestamp};

fn evaluate(
    correlator: &Correlator,
    events_since: impl Fn(Timestamp) -> Vec<Event>,
    window: TimeSpan,
    arrival_delay: TimeSpan,
) -> Result<Report, Errors<EventError>> {
    let as_of = Timestamp::from(SystemTime::now()) - arrival_delay;
    correlator.run(events_since(as_of - window), as_of)
}
```

- `window` must be longer than the time that the events of one incident can span.
- `arrival_delay` is the time after which all events are expected to have arrived.
  The absence of an event is confirmed only up to `as_of`.
- An invalid event, such as one with an empty entity, is an error for the complete run.
  With `Correlator::skip_invalid_events`, a run excludes invalid events and lists them in
  `Report::invalid_events`.
- Each run evaluates all events that it receives, and the application stores the
  events. A result has the same
  [id](https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md#ids-of-results)
  in each run, so the application can recognize the results that it has already
  processed. An incident is identified by the id of its first cause, which can change
  if further events arrive.

With the feature `serde`, a report and its parts can be serialized, for example as JSON:

```rust
use chainette::{Correlator, Report};

fn json(correlator: &Correlator, report: Report) -> serde_json::Result<String> {
    serde_json::to_string(&report.with_impacts(correlator.topology()))
}
```

The result is the same as the output of `chainette run --json`. An application can also
serialize a single incident or finding. The
[reference](https://github.com/CharmingGroot/chainette/blob/main/docs/CLI.md#run)
describes the keys.

A condition that the rule format does not support can be registered as a Rust
[function](https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md#function).

## Command line

```sh
cargo install chainette-cli
```

The following command applies the rules of an example to its events:

```sh
cd examples/network
chainette run --rules rules.yaml --topology topology.yaml events.jsonl
chainette run --rules rules.yaml --topology topology.yaml --html report.html events.jsonl
```

The first incident of the result:

```text
incident 1: u1, u2
  cause: f1 (equipment_fault at switch-b, 2026-01-05T14:00:00Z), explains u1, u2
    impact of a failure: 2 lost (ap-1, switch-c), 1 dependent (door-reader), 1 rerouted (switch-d)
  other cause: equipment_fault@switch-c#u1 (equipment_fault at switch-c, no event), explains u1, u2
  ...
```

`chainette explain` prints the first condition that failed for given events, and
`chainette test` compares the result with an expected result. `chainette diff` prints the
differences between the reports of two evaluations. `chainette impact` prints the entities that a
failure of a given entity affects.

## AI agents

An agent can use the command line directly: `run --json` prints the result as JSON, and
`test` reports a difference with the exit status. The
[plugin for Claude Code](https://github.com/CharmingGroot/chainette/tree/main/plugins/chainette)
contains instructions for writing, validating and testing rules:

```text
/plugin marketplace add CharmingGroot/chainette
/plugin install chainette@chainette
```

Other agents can use the same instructions in
[SKILL.md](https://github.com/CharmingGroot/chainette/blob/main/plugins/chainette/skills/chainette/SKILL.md).
The agent writes the rules. The result is determined by the rules only.

## Out of scope

- collection, parsing and classification of logs
- storage
- user interfaces with live data, and notifications
- automated remediation

## License

[Apache License 2.0](https://github.com/CharmingGroot/chainette/blob/main/LICENSE)
