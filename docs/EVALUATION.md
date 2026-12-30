# Evaluation

This document describes how often the rules for one domain find the correct cause, compared with
two simple methods. On synthetic networks, the rules find the correct cause more often than both
methods. On recordings of a Kubernetes cluster, they find it less often than the method that
selects the first event of the same incident. The tool, the rules and the definitions of the metrics are in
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

### Reproduction

```sh
cargo run --release -p chainette-eval -- network \
  --rules crates/chainette-eval/rules/network.yaml --interval 20 \
  --max-comparisons 100000000 <dataset>...
```

The options `--single-path` and `--unknown-cables 10` create the incomplete topologies. The
hashes in the output identify the datasets and the rules.

## Recorded clusters (2026-12-30)

### Data

The 35 scenarios for site reliability engineering in
[`ibm-research/ITBench-Lite`](https://huggingface.co/datasets/ibm-research/ITBench-Lite)
(revision `d0916b0`, Apache-2.0). Each scenario is a recording of a Kubernetes cluster in which
one fault was created, with a description of the known cause by the authors of the dataset.

| Scenarios | Number | Use |
|---|---|---|
| 18, 20, 24, 80, 81 | 5 | writing the rules and the conversion. The SHA-256 hashes of their names are the smallest |
| 11 | 1 | excluded, because it contains no alerts |
| 38 | 1 | excluded, because the known cause does not describe an entity with an event |
| others | 28 | evaluation |

The topology is created from the recorded objects. The known causes are used only for the
metrics.

### Procedure

1. The rules and the conversion were merged before the evaluation (commit `7e22cf9`, hash of the
   rules `1b3bd6681625fa46`). The threshold below was also defined before the evaluation.
2. Before the evaluation, only the readability of the input files was checked, with a known cause
   of another scenario and without the output. This check found an error in the reader for
   Scenario-38, which was corrected before the merge.
3. The first run stopped without a result, because the file with the known cause of one scenario
   contains a repeated key. The reader now accepts repeated keys in these files.
4. The second run had a result, but the tool did not read all known causes. It ignored the names
   of the entities in 9 files, which use `name` instead of `filter`, and it interpreted patterns
   such as `.*name` as the end of a name in 2 other files. Both errors were corrected after the
   result was known.
5. The third run is the result below. The rules, the conversion of the events and the topology
   are the same in all runs.

### Result

A cause is correct if it is the entity of the known cause. A tie and a fault without an incident
are counted as incorrect.

| Method | First cause correct | Among the first three | Second run, first cause correct |
|---|---|---|---|
| rules | 13 of 28 (46.4%) | 22 of 28 (78.6%) | 10 of 28 (35.7%) |
| first event of the same incident | 21 of 28 (75.0%) | | 11 of 28 (39.3%) |
| groups by time, first event | 15 of 28 (53.6%) | | 9 of 28 (32.1%) |

| Metric | Threshold | Result | |
|---|---|---|---|
| first cause correct | more often than the first event of the same incident | 13 and 21 of 28 | not reached |

The threshold was not reached in the second run either. The known causes do not contain the events
of a fault, so that the F1 value of the pairs is not calculated.

### Incorrect results

| Scenarios | Number | Reason |
|---|---|---|
| 2, 4, 6, 7, 8, 9, 13, 14 | 8 | tie between the changed configuration and a service that was changed at most 2 seconds later |
| 33 | 1 | tie between two services that were changed within 8 seconds |
| 1, 12 | 2 | no incident for the fault. The entity of the unexplained event is correct |
| 34 | 1 | the failed service has no event. The rules select the service that uses it |
| 91 | 1 | the only event of the affected service occurred before the fault |
| 29 | 1 | the known cause has a name that does not occur in the recording. The selected cause is the injected fault for the same service |
| 102 | 1 | the known cause is the namespace. The selected cause is a resource quota of this namespace |

- In 9 of the 15 scenarios, the correct cause is one of two tied causes. The rules do not contain
  the relation that a change of the configuration causes the change of a service, and the library
  does not use the order of the events to resolve a tie.
  The rule `change-causes-change` was added after the evaluation and is not part of this result.
- The first event of the incident is correct for all of these 9 scenarios, because the recordings
  contain the change that caused the fault as an event. In Scenario-13, both changes have the same
  time, and the order of the names determines the first event.
- Scenario-23 is the only scenario in which the rules are correct and the first event is not.

### Limits

- The faults were created on purpose in a test environment. They are not failures of a production
  system.
- With 28 scenarios, one scenario corresponds to 3.6 percentage points.
- For 9 of the 28 scenarios, the known cause is an object of the tool for fault injection, and the
  recording contains the events of this tool. For most others, the recording contains the change
  itself. The cause is therefore easier to find than in an environment without this information.
- All scenarios use the same application.
- The rules were written with five scenarios, none of which contains a changed configuration object.
- The known causes of the scenarios were read after the evaluation to describe the incorrect
  results. The scenarios are not used to evaluate changed rules.

### Datasets

| Dataset | Events | Hash |
|---|---|---|
| Scenario-1 | 3 | `ee22bbe259a53bc7` |
| Scenario-2 | 10 | `145a85259de3c04c` |
| Scenario-4 | 5 | `8597b97753cfff00` |
| Scenario-5 | 11 | `0af6d0670836e775` |
| Scenario-6 | 7 | `79fb7f9c1c070f3f` |
| Scenario-7 | 11 | `bf97eed1d3a6433c` |
| Scenario-8 | 4 | `6129d347063a2207` |
| Scenario-9 | 5 | `f04c8f8ffc1bf905` |
| Scenario-12 | 4 | `c4aa7bfac2f30063` |
| Scenario-13 | 11 | `ddf7b75d9ecec523` |
| Scenario-14 | 7 | `68c20464b522d559` |
| Scenario-15 | 16 | `a81fdd1868e23b88` |
| Scenario-16 | 13 | `d538e7a22b9f2f39` |
| Scenario-17 | 11 | `a27fc77ccf1679e2` |
| Scenario-19 | 11 | `5a6c0e861c32231b` |
| Scenario-21 | 15 | `ae263ba1d54427b1` |
| Scenario-22 | 6 | `3d6e401982b657fc` |
| Scenario-23 | 17 | `dde81dd02bee41ec` |
| Scenario-25 | 7 | `d5b86014b4bdb9ed` |
| Scenario-29 | 8 | `837be6f687498db8` |
| Scenario-31 | 5 | `fb2f07c70efc523d` |
| Scenario-33 | 7 | `0e50cc82c874fd33` |
| Scenario-34 | 20 | `a74f1fc14cc2ee91` |
| Scenario-35 | 5 | `ad0c8a45cb6128a8` |
| Scenario-38 | 7 | `497ee843b6892bf0` |
| Scenario-83 | 6 | `4f0e4a9ddb7e12cf` |
| Scenario-91 | 6 | `f1b2d3e7203d55bc` |
| Scenario-102 | 8 | `183bc58692207e08` |
| Scenario-105 | 15 | `b13887f29ef19838` |

### Reproduction

```sh
cargo run --release -p chainette-eval -- cluster \
  --rules crates/chainette-eval/rules/cluster.yaml <dataset>...
```

The result was calculated with the rules of commit `7e22cf9`.
