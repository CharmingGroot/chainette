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
