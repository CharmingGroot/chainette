# Evaluation

This document describes how often the rules for one domain find the correct cause, compared with
two simple methods. The tool, the rules and the definitions of the metrics are in
[`crates/chainette-eval`](../crates/chainette-eval/README.md).

## Synthetic networks (2026-12-30)

### Data

Six datasets with 350 faults each, created by a
[generator for synthetic telecommunication networks](https://github.com/samyama-ai/telecom-synthetic-data-generator)
(commit `367b072`, configuration `large.yaml`). The time between the starts of two faults was
reduced to 20 minutes, so that faults overlap.

| Network | Seed | Sites | Devices | Events | Hash |
|---|---|---|---|---|---|
| Abilene | 11 | 11 | 144 | 8,325 | `f765f97c33c26ddd` |
| Abilene | 12 | 11 | 142 | 8,659 | `fa6fced5c44d8a67` |
| Abilene | 13 | 11 | 144 | 7,889 | `e5bfe3899bc32c16` |
| Synth24 | 11 | 24 | 309 | 7,149 | `4ddab7096cf71b0f` |
| Synth24 | 12 | 24 | 315 | 8,868 | `bc2055904c8ccd77` |
| Synth24 | 13 | 24 | 315 | 7,491 | `8dcaddb96b0fb6c4` |

Abilene is a network of the [Internet Topology Zoo](https://github.com/sk2/topologyzoo)
(CC BY 4.0). Synth24 is an artificial network with 24 sites, which is not published.

68 of the 2,100 faults have no events. They are excluded, and 2,032 faults remain.

### Procedure

1. The rules and the conversion were written with another dataset (Abilene, seed 1). Its result
   is not included here.
2. The rules were merged before the evaluation (commit `b0bac2a`, hash of the rules
   `b0a641ee6fbb76b4`). The thresholds below were also defined before the evaluation.
3. The first run stopped without a result. In the dataset Synth24 with seed 12, the rule
   `site-degrades-service` exceeded the default limit of 1,000,000 comparisons, and the tool
   stops if a rule is skipped. The
   option `--max-comparisons` was added to the tool, and the second run used a limit of
   100,000,000 for all datasets. The rules, the conversion and the metrics were not changed. The
   limit does not change the result of a rule that is not skipped.

### Result

Each fault is compared with the incident that contains the largest number of its events. A cause is
correct if it is the device or the site that failed. A fault without an incident is counted as
incorrect.

| Method | First cause correct | Among the first three | Pairs F1 |
|---|---|---|---|
| rules | 1,777 of 2,032 (87.5%) | 1,913 of 2,032 (94.1%) | 0.923 |
| first event of the same incident | 718 of 2,032 (35.3%) | | 0.923 |
| groups by time, first event | 447 of 2,032 (22.0%) | | 0.796 |

| Metric | Threshold | Result | |
|---|---|---|---|
| first cause correct | at least 85% | 87.5% | reached |
| among the first three | at least 93% | 94.1% | reached |
| pairs F1 | at least 0.94 | 0.923 | not reached |

For 52 more faults, several causes were tied and only some of them were correct. They are counted
as incorrect in the first column.

| Network and seed | First cause correct | First event of the incident | Among the first three | Pairs F1 |
|---|---|---|---|---|
| Abilene 11 | 304 of 340 (89.4%) | 121 (35.6%) | 327 (96.2%) | 0.941 |
| Abilene 12 | 293 of 336 (87.2%) | 104 (31.0%) | 316 (94.0%) | 0.896 |
| Abilene 13 | 285 of 340 (83.8%) | 117 (34.4%) | 310 (91.2%) | 0.943 |
| Synth24 11 | 300 of 338 (88.8%) | 135 (39.9%) | 320 (94.7%) | 0.963 |
| Synth24 12 | 292 of 339 (86.1%) | 112 (33.0%) | 317 (93.5%) | 0.882 |
| Synth24 13 | 303 of 339 (89.4%) | 129 (38.1%) | 323 (95.3%) | 0.977 |

### Incomplete topology

| Topology | First cause correct | First event of the incident | Among the first three | Pairs F1 |
|---|---|---|---|---|
| complete | 1,777 (87.5%) | 718 (35.3%) | 1,913 (94.1%) | 0.923 |
| one path to each device | 1,742 (85.7%) | 705 (34.7%) | 1,883 (92.7%) | 0.922 |
| 10% of the cables unknown | 1,626 (80.0%) | 648 (31.9%) | 1,747 (86.0%) | 0.895 |

### Kinds of faults

This table and the output of the tool also count faults without an incident if the entity of the
unexplained event is correct. There are 61 such faults with the complete topology, so that the
sum is 1,838.

| Fault | First cause correct |
|---|---|
| power failure of a site | 166 of 169 (98.2%) |
| software crash | 288 of 296 (97.3%) |
| configuration change | 248 of 255 (97.3%) |
| card failure | 410 of 426 (96.2%) |
| device failure | 133 of 140 (95.0%) |
| cut cable | 272 of 312 (87.2%) |
| port failure | 321 of 434 (74.0%) |

If a port fails, both ends of the cable report a lost signal. The rules select the end that
reports first.

### Limits

- The data are synthetic. The author of the rules knew how the generator distributes the effects
  of a fault. The result shows that the library applies such rules as intended. It is not a
  measure of the accuracy in a real network.
- The datasets had been used once before to evaluate a prototype with other code. The rules of
  this evaluation were not run on them before.
- The rules, the network and the times of the events differ in each application. The numbers do
  not apply to other rules.

An evaluation with data from another domain follows.

### Reproduction

```sh
cargo run --release -p chainette-eval -- network \
  --rules crates/chainette-eval/rules/network.yaml --interval 20 \
  --max-comparisons 100000000 <dataset>...
```

The options `--single-path` and `--unknown-cables 10` create the incomplete topologies. The
hashes in the output identify the datasets and the rules.
