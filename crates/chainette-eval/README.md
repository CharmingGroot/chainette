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
| `--max-comparisons <number>` | largest number of comparisons for each rule. The evaluation stops if a rule requires more |

The alarms are converted to events with one of the kinds `unreachable`, `signal_lost`,
`neighbor_lost`, `service_degraded`, `fault` and `measurement`. The kind depends only on fields
of the alarm. The known causes are used only for the metrics.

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
