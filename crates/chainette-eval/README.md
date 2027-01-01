# chainette-eval

Applies correlation rules to datasets with known causes and prints how many causes are
correct. The crate is not published. The repository does not contain the datasets.

## Synthetic networks

The datasets are created by
[`samyama-ai/telecom-synthetic-data-generator`](https://github.com/samyama-ai/telecom-synthetic-data-generator)
(commit `367b072`, Apache-2.0). The rules were written with a dataset for the network Abilene of
the [Internet Topology Zoo](https://github.com/sk2/topologyzoo) (CC BY 4.0). A dataset is a directory with
`nodes.jsonl`, `edges.jsonl`, `ground_truth.jsonl` and `manifest.json`.

```sh
cargo run --release -p chainette-eval -- network \
  --rules crates/chainette-eval/rules/network.yaml --interval 20 <dataset>...
```

| Option | Meaning |
|---|---|
| `--rules <file>` | rule file |
| `--interval <minutes>` | time between the starts of two faults. The default is the time in the dataset. A shorter time causes faults to overlap |
| `--unknown-cables <percent>` | percentage of the cables that the topology does not contain. The selection depends only on the names of the ports |
| `--single-path` | the topology contains only one path to each device, without information about redundancy |
| `--known-incidents` | the rules are applied to the alarms of each incident in the dataset separately. It cannot be combined with `--interval` |
| `--max-comparisons <number>` | largest number of comparisons for each rule. The evaluation stops if a rule requires more |

The alarms are converted to events with one of the kinds `unreachable`, `signal_lost`,
`neighbor_lost`, `service_degraded`, `fault` and `measurement`. The kind depends only on fields
of the alarm. The known causes are used only for the metrics.

With `--known-incidents`, the task is the one that the generator defines for its datasets. Each fault of
the part `eval` has an incident with alarms, which can include alarms of other faults. The rules
receive only these alarms and the topology of the whole network. A fault without alarms is counted
as incorrect. The result of the rules is the cause of the first incident in the report, or the entity
of the first unexplained event if there is no incident. The output contains three simple methods,
which do not use the topology:

| Method | Cause |
|---|---|
| `first critical event` | location of the earliest alarm with the severity `critical` |
| `first event` | location of the earliest alarm |
| `most events` | location with the most alarms |

The dataset with which the rules and the conversion were written is not part of the
evaluation. The output starts with hashes of the rules and the datasets, so that a result can
be assigned to a version of the rules.

## Recorded clusters

The scenarios for site reliability engineering in
[`ibm-research/ITBench-Lite`](https://huggingface.co/datasets/ibm-research/ITBench-Lite)
(revision `d0916b0`, Apache-2.0) are recordings of a Kubernetes cluster in which one fault was
created. A dataset is the directory of one scenario with `alerts/`, `k8s_events_raw.tsv`,
`k8s_objects_raw.tsv` and `ground_truth.yaml`.

```sh
cargo run --release -p chainette-eval -- cluster \
  --rules crates/chainette-eval/rules/cluster.yaml <dataset>...
```

The rules and the conversion were written with Scenario-18, Scenario-20, Scenario-24,
Scenario-80 and Scenario-81. These are the five scenarios for which the SHA-256 hash of the name is
smallest. They are not part of the evaluation.

| Kind | Source |
|---|---|
| `changed` | the content of an object differs from the previous record, or the object was created during the recording |
| `injected` | a tool for fault injection reports that it applied a fault |
| `failed` | warning of the cluster for a workload, or an alert for a pod or a workload |
| `errors`, `slow`, `no_requests` | alerts for the requests of a service |
| `symptom` | other alerts for a workload |

- The topology is created from the recorded objects. A workload uses the services whose names its
  environment variables contain. Services, network policies, quotas and autoscalers are linked
  to the workloads that they select.
- The objects of a namespace with the same name, such as a deployment and its service, are one
  entity. A pod is represented by its workload.
- Events before the first record of the objects are not used. An event is also not used if the
  previous event of the same kind and entity occurred at most 10 minutes before.
- `ground_truth.yaml` is used only for the metrics. It does not contain the events of the
  fault. The events of all entities that it lists are used to find the incident of the fault,
  and `pairs F1` is not printed.
- The objects with which the faults were injected are part of the recordings. A production
  environment does not contain such a direct indication of the cause.

The output lists the selected and the correct causes for each scenario.

## Recorded applications

[RCAEval](https://doi.org/10.5281/zenodo.14590730) by Luan Pham
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)) contains recordings of three
applications in which one fault was created: Online Boutique (OB), Sock Shop (SS) and Train Ticket
(TT). The parts RE1, RE2 and RE3 contain different kinds of faults. A dataset is the directory of
one recording. The name of its parent directory is
`<service>_<fault>`, in one case followed by a number. If the fault is in the calls between two
services, the name contains both, such as `<service>+<service>_<fault>`, and each of them is a
correct cause.

| File | Content |
|---|---|
| `simple_metrics.csv`, `simple_data.csv` or `data.csv` | metrics of the services |
| `inject_time.txt` | time of the injection |
| `traces.csv`, optional | calls between the services |
| `pod-node-1.csv`, optional | machine of each container |

```sh
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/online-boutique.yaml <dataset>...
```

The recordings of RE1 require `--usual-time 5`, because their faults start earlier.

The rules and the limits were written with all 240 recordings of OB and TT in RE2 and RE3 and with
39 recordings of the other parts, so that their results for these recordings do not show how often
they are correct for others. The 39 recordings are all recordings of the pairs of service and fault
for which the SHA-256 hash of `<service>_<fault>` is smallest: two pairs for each application in RE1
and for RE2-SS, and one pair for RE3-SS. The rules were evaluated on the other 456 recordings.
The first version was written with 43 of the recordings and evaluated on another 197. The
[results](../../docs/EVALUATION.md) contain the commits of all versions.

The third version was changed after these evaluations, with all of these recordings and with 430
recordings of [RCABench](https://doi.org/10.5281/zenodo.17105974), the dataset of *Rethinking the
Evaluation of Microservice RCA with a Fault Propagation-Aware Benchmark*
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)). It was evaluated on the other 992
recordings of RCABench. The weight 8 in the rules was selected with the 430 recordings and those of
RCAEval. With larger weights, the first incident has the correct cause for more of them.

After this evaluation, the rule `slow-connection-affects-other-service` was added with all recordings
of RCABench. The rules with this change were evaluated on 147 recordings of OpenRCA 2.0. After this
evaluation, the event for consecutive failed calls was added with all recordings of RCABench and
OpenRCA 2.0. The events with this change have not been evaluated on other recordings.

| Kind | Metric | Factor | Difference |
|---|---|---|---|
| `slow` | `latency-50`, `latency-90` or `latency` | 2 | 50 ms |
| `errors` | `error` | 2 | 0.3 |
| `cpu_high` | `cpu` | 1.3 | 4 |
| `cpu_high` | `cpu-limit`, in percent of the limit of the container | 1.3 | 40 |
| `memory_high` | `mem` | 1.3 | 30 MB |
| `disk_busy` | `diskio` | 5 | 10 MB/s |
| `connections_high` | `socket` | 1.8 | 4 |
| `connection_slow` | delay between two services | 6 | 50 ms |
| `calls_failed` | failed calls | 2 | 1 |
| `restarted` | `restarts` | 1 | 0.5 |

- The metrics are averaged over periods of 15 seconds. The first 10 minutes of a recording
  define the usual values. The option `--usual-time` changes this time. It must end before the
  fault starts.
- An event is created if two consecutive periods exceed three limits: the median of the usual
  values multiplied by the factor, the median plus the difference, and 1.2 times the 95th
  percentile of the usual values. The time of the event is the start of the first period.
- The value `excess` of an event is the size of the change. It is the difference between the
  larger value of the two periods and the median, divided by the difference between the limit and
  the median. For `slow` and `connection_slow`, `added` is the difference in seconds, and
  `added_tenth` is a tenth of `added`.
- The delay between two services is the time that the caller measured minus the time that the
  called service measured. The median and the 90th percentile of each period are used. The event
  occurs at both services. Its value `peer` contains the other service, and its value `connection`
  is the same for both events.
- A failed call has a status code of gRPC from 1 to 16 or a status code of HTTP from 400. If a
  failed call leads to further failures, only the call that failed first is counted.
- `calls_failed` is also created if 5 consecutive calls to a service fail, so that a service with few
  calls can have this event. The time of the event is the period of the first failed call, and
  `excess` is the number of consecutive failed calls divided by 5. The event is not created if 5
  consecutive calls already failed in the usual time. The limit is the default value of
  `consecutive_5xx` in the
  [outlier detection of Envoy](https://www.envoyproxy.io/docs/envoy/latest/intro/arch_overview/upstream/outlier).
- Only services of the topology have events. The names of the services in the calls are compared
  without regard to upper and lower case.
- An event is not used if the previous event of the same kind and entity occurred at most 10
  minutes before. Rows without a time are not used.
- For OB and TT, the links `calls` are the calls in the traces of 43 recordings. Calls to services
  without traces were added from the architecture of the application, databases are linked to the
  service with the same name, and `ts-ui-dashboard` is linked to the services that have calls
  without a caller. For SS, the links are the calls in the source code of the application. The
  [topologies](topologies/README.md) contain their source and license. The
  link `only_caller` is created for a service that only one other service calls.
- The services on the same machine belong to a group of the kind `machine`.
- The name of the parent directory is used only to count the correct causes. `inject_time.txt`
  is used only to find the incident of the fault: the events up to 5 minutes after the injection
  belong to the fault.
- The recordings contain no changes of the configuration and no records of the injection, so
  that the cause must be found from its effects.

### Conversion of RCABench

The archive `rcabench-absolute_anomaly.tar.gz` of
[RCABench](https://doi.org/10.5281/zenodo.17105974) contains 1,422 recordings of Train Ticket. The
script `rcabench.py` converts them to the files above. It requires
[pyarrow](https://pypi.org/project/pyarrow/).

```sh
python3 crates/chainette-eval/scripts/rcabench.py --part check <archive> <output>
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/train-ticket-rcabench.yaml \
  --usual-time 3 <output>/*/*
```

The SHA-256 hash of the name of a recording defines its part. The rules, the conversion and the
topology were written with the parts `writing` and `check`.

| Part | Recordings | Hash, as a share of the largest value |
|---|---|---|
| `writing` | 140 | less than 0.1, and one recording that was used before the parts were defined |
| `check` | 290 | from 0.1 to less than 0.3 |
| `evaluation` | 992 | from 0.3 |

- The known causes are used only for the name of the directory, and the time of the injection only
  for `inject_time.txt`. Most recordings have two correct causes, because the fault is in the calls
  between two services.
- The processor and the memory of a service are the sums of its pods. If a recording contains the
  use of the processor relative to the limit, it replaces the absolute use.
- `restarts` counts restarts of containers since the start of the recording. A pod that replaces
  another pod of the same service is also a restart.
- The metrics of the requests are the median and the 90th percentile of their durations and the
  number of errors per second, in periods of 15 seconds.
- The traces do not contain the called service if a call has no answer. The called service is the
  first service that the same operation usually calls and that did not answer. If a gateway without
  traces answers 502, 503 or 504, the called service is the one that usually answers the same
  request. The first three minutes define the usual calls.
- The program that sends the test requests is not part of the application, and it has no events.

### Conversion of OpenRCA 2.0

[OpenRCA 2.0](https://huggingface.co/datasets/anon-ops/ops-lite) (revision `581eba3`, Apache-2.0)
contains recordings of three applications. The publisher is anonymous. The 148 recordings of Hotel
Reservation and the 32 recordings of the OpenTelemetry Demo are used. The recordings of Train Ticket
are not used, because many of them are also part of RCABench. The script `openrca2.py` converts the
recordings. The directory `cases` of the dataset contains their files, except for `label.json`, which
is in the directory `answers`.

```sh
python3 crates/chainette-eval/scripts/openrca2.py --part evaluation <dataset> <output>
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/hotel-reservation.yaml \
  --usual-time 4 <output>/hotel-reservation/*/* > hotel-reservation.txt
python3 crates/chainette-eval/scripts/compare_openrca2.py \
  <dataset> hotel-reservation.txt opentelemetry-demo.txt
```

The conversion and the topologies were written with the part `conversion`. The rules were not changed.

| Part | Recordings | SHA-256 hash of the name, as a share of the largest value |
|---|---|---|
| `conversion` | 33 | less than 0.1 |
| `evaluation` | 147 | from 0.1 |

The conversion is the one of RCABench with these differences:

- The first 4 minutes define the usual values, because the fault starts after 5 minutes. The metrics
  are measured at irregular times, and 3 minutes often contain too few values. The minute before the
  fault can contain events that do not belong to it.
- A correct cause is a service with the role `required` or a service in `also_accept`. Services with
  another role are not correct causes.
- `restarts` keeps its value until the next measurement.
- If a failed call has no answer, the called service is the only service that usually answers calls
  with the same name. If several services answer such calls, the method for RCABench is used.
- If a caller received an error without a status code of HTTP, the request of the called service has
  failed, even if its own status is not set.

Most recordings of the part `conversion` contain a stopped container, whose cause is easier to find,
and most recordings of the dataset are from Hotel Reservation. The script `compare_openrca2.py`
therefore also prints the results for each kind of fault and for each application, and the average in
which each kind has the same weight. The following criteria were defined before the evaluation. The
compared methods are `first of all events`, `largest change` and `largest weight`.

1. The first incident has a correct cause for at least 80% of all recordings.
2. The first incident is correct more often than each of the three methods. The 95% intervals of the
   differences are above 0. The pairs of service and fault are resampled, because their recordings
   are similar.
3. In the recordings without a stopped container, the first incident is correct more often than each
   of the three methods.

A recording with several faults counts as correct if one of them is found. The script also prints for
how many of these recordings all faults are causes of incidents, and how many recordings have an
incident with a cause that is neither correct nor `optional`. With the option `--before-fault`,
`openrca2.py` converts only the 5 minutes before the fault. An incident in these recordings is a
false alarm.

## Synthetic records of orders, invoices and payments

[FinRCA-Bench](https://github.com/PratikGhawate/FinRCA-AI-Bench) (commit `76c93ec`, MIT License) contains
synthetic tables of purchase orders, invoices, approvals, payments, bank transactions and journals.
The script `finrca.py` converts the tables to events, the command `chainette` applies the rules, and
`score_finrca.py` compares the created events with the known causes.

```sh
python3 crates/chainette-eval/scripts/finrca.py <dataset>/data/benchmark/full > events.jsonl
cargo run --release -p chainette-cli -- run --json --as-of 2026-06-30T23:59:59Z \
  --rules crates/chainette-eval/rules/settlement.yaml events.jsonl > result.json
python3 crates/chainette-eval/scripts/score_finrca.py \
  <dataset>/data/benchmark/test/rca_ground_truth.jsonl result.json
```

The rules and the conversion were written with the part `train`. They do not use a topology, because the
records refer to each other by their values, such as the number of an order or a payment reference.

| Comparison | Rules |
|---|---|
| a line of an invoice with the line of the order | price above the order by more than 2%, other quantity |
| an invoice with the order and with other invoices | other vendor, same number twice |
| the sum of the payments with the amount of an invoice | paid twice, paid in part |
| a payment with the bank transaction that has the same reference | missing on one side, other amount, two exchanged amounts |
| a payment with its journal | other amount, other period |
| a payment with earlier records | account that was replaced, missing approval for the amount |

- The status of an invoice is the status at the closing date of the tables. It is a separate event at
  this time.
- The names of the causes in `score_finrca.py` are the kinds of the events that the rules create. If a
  record has several results, the first one in the order of the script counts. This order was
  defined with `train`.

## Metrics

Each fault is compared with the incident that contains most of its events. Causes are compared
by location: a card or a port has the location of its device.

| Output | Meaning |
|---|---|
| `first` | faults for which the first cause is correct. If several causes are tied, all of them must be correct |
| `unexplained` | faults in `first` that have no incident. The entity of an unexplained event is used as its cause |
| `tied` | faults for which only some of the tied causes are correct. They are not included in `first` |
| `first three` | faults with a correct cause among the first three locations |
| `pairs F1` | harmonic mean of precision and recall for pairs of events in the same incident |
| `without events` | faults without an event. They are not included in the other numbers |

## Baselines

| Method | Incidents | Cause |
|---|---|---|
| `rules` | incidents of the rules | cause selected by the library |
| `first event` | incidents of the rules | entity of the first event |
| `time` | events with at most 5 minutes between two consecutive events | entity of the first event |

For recorded applications, the output also contains results that do not use the known time of the
fault. They include recordings without events, which are counted as incorrect.

| Method | Cause |
|---|---|
| `first incident` | selected cause of the first incident in the report |
| `first of all events` | entity of the first event of the recording |
| `largest change` | entity with the event that has the largest `excess` |
| `largest weight` | entity with the largest sum of log2(1 + `excess`) over its events |

The last three methods use neither rules nor a topology.
