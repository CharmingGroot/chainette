# Evaluation

This document describes how often the rules for one domain find the correct cause, compared with
simple methods. On synthetic networks, the rules find the correct cause more often than both
methods. On recordings of a Kubernetes cluster, they find it less often than the method that
selects the first event of the same incident. In three evaluations on recordings of applications,
they find it more often than the simple methods. In a fourth evaluation, with two applications
that were not used for writing these rules, two of three thresholds are not reached. On synthetic
records of orders, invoices and payments, the rules assign every case correctly. Each cause was
created in only one way there, so that this result does not describe real records. The tool, the
rules and the definitions of the metrics are in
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

## Synthetic networks with known incidents (2026-12-31)

### Data

One dataset of the same generator (commit `2856b5c`, configuration `large.yaml`, seed 20261019) for the
network GÉANT of the [Internet Topology Zoo](https://github.com/sk2/topologyzoo) (CC BY 4.0). It has 40
sites, 530 devices and 8,604 events. The hash is `26165b655fd399d7`.

The [paper about the generator](https://arxiv.org/abs/2610.30004) uses the same dataset to compare
methods. The dataset assigns alarms to an incident for each fault. The task is to find the cause of each
of the 200 incidents in the part `eval`. The alarms of an incident can include alarms of other faults.

### Procedure

1. The rules and the conversion are those of the previous evaluation (hash of the rules
   `b0a641ee6fbb76b4`). They were not changed.
2. The definition of a correct cause is the one of the generator. The simple methods were compared with
   the output of the generator for another dataset, and the results were equal.
3. The method was defined before the dataset was created, and the rules were run once. No threshold was
   defined. The option `--known-incidents` was added to the tool afterwards and returns the same
   numbers.

### Result

The 7 faults without alarms are counted as incorrect.

| Method | First cause correct |
|---|---|
| rules | 175 of 200 (87.5%) |
| first critical event | 130 of 200 (65.0%) |
| first event | 85 of 200 (42.5%) |
| location with the most events | 75 of 200 (37.5%) |

- `first critical event` has the highest share of correct first causes in the paper for this dataset. The numbers for
  this method and for the location with the most events are equal to those in the paper.
- For 9 of the 175 faults, the rules create no incident, and the entity of the first unexplained event is
  correct. Without them, the result is 166 of 200 (83.0%).
- For 3 more faults, several causes were tied and only some of them were correct. A correct cause is
  among the first three for 184 faults (92.0%).
- Only the rules are correct for 56 faults, and only `first critical event` for 11.

The difference results from faults whose location has no alarm. If the location has an alarm,
`first critical event` is correct more often than the rules.

| Alarm at a correct location | Faults | Rules | First critical event |
|---|---|---|---|
| yes | 134 | 123 | 130 |
| no | 66 | 52 | 0 |

| Fault | Faults | Rules | First critical event |
|---|---|---|---|
| power failure of a site | 12 | 12 | 0 |
| software crash | 23 | 22 | 16 |
| configuration change | 21 | 20 | 19 |
| card failure | 40 | 38 | 29 |
| device failure | 16 | 15 | 0 |
| cut cable | 40 | 33 | 33 |
| port failure | 48 | 35 | 33 |

### Limits

- The rules were written with a dataset of the same generator, and their author knew how it distributes
  the effects of a fault. The result therefore does not show that the library finds causes better than
  other methods in general.
- The result describes the library together with these rules. It does not apply to other rules.
- The data are synthetic, and the result is based on one dataset.

### Reproduction

```sh
cargo run --release -p chainette-eval -- network \
  --rules crates/chainette-eval/rules/network.yaml --known-incidents <dataset>
```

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

## Recorded applications (2026-12-30)

### Data

The parts RE2 and RE3 of
[RCAEval: A Benchmark for Root Cause Analysis of Microservice Systems](https://doi.org/10.5281/zenodo.14590730)
by Luan Pham ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), for the applications
Online Boutique (OB) and Train Ticket (TT). Each recording contains metrics of the services and
one fault that was created in one service. Each pair of service and fault is recorded at least
three times. Events were created from the metrics. The recordings are not part of this repository.

| Part | Recordings | Writing the rules | Evaluation |
|---|---|---|---|
| RE2-OB | 90 | 15 | 75 |
| RE2-TT | 90 | 15 | 75 |
| RE3-OB | 30 | 6 | 24 |
| RE3-TT | 30 | 7 | 23 |

- The recordings for writing the rules are all recordings of the pairs of service and fault with
  the smallest SHA-256 hashes, five pairs for each part of RE2 and two for each part of RE3.
- One directory in RE2-OB without the file `simple_metrics.csv` was excluded.
- The name of the service with the fault and the time of the fault are used only to count the
  correct causes.

### Procedure

1. The rules, the limits of the metrics and the topologies were merged before the evaluation
   (commit `3e1f3c6`, hash of the rules `a5dcea9cee880216`). The threshold below was also defined
   before the evaluation.
2. Before the evaluation, the names of all directories were known, and the column names and the
   times of four recordings for the evaluation had been read. Their values had not been read.
3. The first run stopped for RE2-OB without a result, because two recordings contain rows without
   a time. In RE3-TT, the tool read the name of the service incorrectly for three recordings,
   because their directory name ends with a number (`ts-route-service_f3_1`).
4. Both errors were corrected after the results of the other parts were known. The second run is
   the result below. The rules, the limits and the topologies are the same in both runs. The events
   and the selected causes of RE2-TT, RE3-OB and RE3-TT are also the same.

The rules were changed after the evaluation, and the 197 recordings were used for the changes. The
result applies only to the commit `03b027b`, which contains the rules of the evaluation and both
corrections.

### Result

A tie, a fault without an incident and a fault without an event are counted as incorrect.

| Method | First cause correct | Among the first three |
|---|---|---|
| rules | 155 of 197 (78.7%) | 163 of 197 (82.7%) |
| first event of the same incident | 138 of 197 (70.1%) | |
| groups by time, first event | 109 of 197 (55.3%) | |

| Metric | Threshold | Result | |
|---|---|---|---|
| first cause correct | more often than the first event of the same incident | 155 and 138 of 197 | reached |

The rules and the first event are both correct for 135 faults. Only the rules are correct for 20
faults, and only the first event for 3 faults.

| Part | Rules | First event | Groups by time |
|---|---|---|---|
| RE2-OB | 71 of 75 | 61 of 75 | 64 of 75 |
| RE2-TT | 51 of 75 | 46 of 75 | 30 of 75 |
| RE3-OB | 11 of 24 | 9 of 24 | 13 of 24 |
| RE3-TT | 22 of 23 | 22 of 23 | 2 of 23 |

- In RE3-TT, the rules are not better than the first event.
- In RE3-OB, the groups by time have more correct causes than the rules. A single event is a group
  by time, but it is not an incident of the rules.
- For 17 faults, the rules create no incident, but the entity of the unexplained event is correct.
  If these faults are counted as correct, the result is 172 of 197 for the rules and 155 of 197 for
  the first event.

| Fault | Rules | First event |
|---|---|---|
| processor load (`cpu`) | 21 of 24 | 21 of 24 |
| memory use (`mem`) | 25 of 27 | 27 of 27 |
| disk load (`disk`) | 26 of 30 | 25 of 30 |
| connections (`socket`) | 24 of 24 | 23 of 24 |
| network delay (`delay`) | 10 of 18 | 6 of 18 |
| packet loss (`loss`) | 16 of 27 | 5 of 27 |
| faults of RE3 (`f1` to `f5`) | 33 of 47 | 31 of 47 |

### Incorrect results

| Reason | Number |
|---|---|
| another service is selected | 18 |
| no incident for the fault. The entity of the unexplained event is correct | 17 |
| tie between the service with the fault and another service | 5 |
| no event of the fault | 2 |

- 11 of the 18 faults with another selected service are network delay or packet loss. These faults
  have no event for a resource, and the services that the affected service calls can also become
  slow.
- For the three faults `ts-travel-service_delay`, all services that this service calls also have
  other callers. The rule for a slow network of the calling service requires services with only one
  caller.

### Limits

- The faults were created on purpose in test environments with artificial requests. They are not
  failures of a production system.
- The recordings of one pair of service and fault are similar, so that the 197 recordings are not
  independent of each other.
- The recordings for writing the rules and for the evaluation have different pairs of service and
  fault, but the same applications and mostly the same services. The exceptions are the three
  recordings `ts-route-service_f3_1`, whose pair was also used for writing the rules. Without them,
  the result is 153 of 194 for the rules and 136 of 194 for the first event.
- The kinds of the events and the limits of the metrics are part of the conversion in this
  repository. Other limits lead to other events and other results.
- The known causes were read after the evaluation to describe the incorrect results. The
  recordings are not used to evaluate changed rules.

### Reproduction

```sh
git checkout 03b027b
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/online-boutique.yaml <dataset>...
```

Train Ticket requires the topology `train-ticket.yaml`. The hashes of the topologies are
`f116acc13d62e039` and `dac334b2c5889723`. The result was calculated with the following archives:

| Archive | MD5 in the data record |
|---|---|
| `RE2-OB.zip` | `b9e23f8842c404b396ffd2becff15de4` |
| `RE2-TT.zip` | `a7fbcd1ada406067dcc50771ae398408` |
| `RE3-OB.zip` | `96947589084348f9d12cba370313458e` |
| `RE3-TT.zip` | `ae1eb5906fb4d13a16a6a5e58faaf30b` |

## Further recorded applications (2026-12-30)

### Data

The other parts of
[RCAEval](https://doi.org/10.5281/zenodo.14590730) by Luan Pham
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)). They include a third application, Sock
Shop (SS). In the part RE1, each pair of service and fault is recorded five times.

| Part | Recordings | Writing the reader and the rules | Evaluation |
|---|---|---|---|
| RE1-OB | 125 | 10 | 115 |
| RE1-TT | 125 | 10 | 115 |
| RE1-SS | 125 | 10 | 115 |
| RE2-SS | 90 | 6 | 84 |
| RE3-SS | 30 | 3 | 27 |

- The 39 recordings for writing are all recordings of the pairs of service and fault with the
  smallest SHA-256 hashes, two pairs for each part of RE1 and RE2 and one for RE3.
- The rules were also written with all 240 recordings of the previous section.
- The evaluation uses only metrics, because these parts contain no usable calls between services.
- The part RE1 contains no metric for the disk.

### Procedure

1. The rules, the limits of the metrics and the topologies were merged before the evaluation
   (commit `e9e50a6`, hash of the rules `2316c64f5e171465`). The thresholds below were also defined
   before the evaluation.
2. Before the evaluation, only the names of the directories and files, the names of the columns and
   the size of the files with calls had been read for the 456 recordings.
3. The option `--usual-time` was 5 for RE1 and 10 for the other parts.
4. The evaluation was run once.

### Result

A tie, a fault without an incident and a fault without an event are counted as incorrect.

| Method | First cause correct | Among the first three |
|---|---|---|
| rules | 390 of 456 (85.5%) | 399 of 456 (87.5%) |
| first event of the same incident | 326 of 456 (71.5%) | |
| groups by time, first event | 296 of 456 (64.9%) | |

| Metric | Threshold | Result | |
|---|---|---|---|
| first cause correct | at least 85% | 85.5% | reached |
| first cause correct | more often than the first event of the same incident | 390 and 326 of 456 | reached |

The first threshold requires 388 correct causes, so that the result is only 2 above it. The
recordings of one pair of service and fault are similar. If the 105 pairs are drawn again at random
with replacement, 95% of the results are between 80.2% and 90.6%, and the difference to the first
event is between 8.1 and 20.3 percentage points.

The rules and the first event are both correct for 320 faults. Only the rules are correct for 70
faults, and only the first event for 6 faults.

| Part | Rules | First event | Groups by time |
|---|---|---|---|
| RE1-OB | 96 of 115 | 88 of 115 | 79 of 115 |
| RE1-TT | 86 of 115 | 67 of 115 | 42 of 115 |
| RE1-SS | 107 of 115 | 91 of 115 | 94 of 115 |
| RE2-SS | 82 of 84 | 70 of 84 | 70 of 84 |
| RE3-SS | 19 of 27 | 10 of 27 | 11 of 27 |

- For Sock Shop, the rules are correct for 208 of 226 faults (92.0%). For the other two
  applications, they are correct for 182 of 230 faults (79.1%).
- The threshold of 85% is not reached in RE1-OB (83.5%), RE1-TT (74.8%) and RE3-SS (70.4%).

| Fault | Rules | First event |
|---|---|---|
| processor load (`cpu`) | 77 of 80 | 79 of 80 |
| memory use (`mem`) | 86 of 90 | 90 of 90 |
| disk load (`disk`) | 64 of 82 | 59 of 82 |
| connections (`socket`) | 15 of 15 | 14 of 15 |
| network delay (`delay`) | 72 of 80 | 46 of 80 |
| packet loss (`loss`) | 57 of 82 | 28 of 82 |
| faults of RE3 (`f1`, `f3`, `f4`) | 19 of 27 | 10 of 27 |

- For processor load and memory use, the first event is correct more often than the rules.

### Incorrect results

| Reason | Number |
|---|---|
| another service is selected | 43 |
| no incident for the fault. The entity of the unexplained event is correct | 10 |
| tie between the service with the fault and another service | 7 |
| no event of the fault | 6 |

- 20 of the 43 faults with another selected service are packet loss, 12 are disk load and 6 are
  network delay.
- 11 of the 12 faults with disk load are in RE1, which has no metric for the disk.
- For 8 of the 43 faults, the only event belongs to another service.

### Limits

- The faults were created on purpose in test environments with artificial requests. They are not
  failures of a production system.
- Two of the three applications and most kinds of faults were also used for writing the rules. For
  180 of the 456 recordings, another part with the same pair of service and fault was used. The
  rules are correct for 139 of these 180 (77.2%) and for 251 of the other 276 (90.9%).
- Of Sock Shop, 19 recordings were used for writing.
- The kinds of the events and the limits of the metrics are part of the conversion in this
  repository. Other limits lead to other events and other results.
- The known causes were read after the evaluation to describe the incorrect results. The
  recordings are not used to evaluate changed rules.

### Reproduction

```sh
git checkout e9e50a6
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/sock-shop.yaml <dataset>...
```

Each application requires its topology, and the recordings of RE1 require `--usual-time 5`. The hash
of the topology `sock-shop.yaml` is `c6ff4cd0df0bc8f4`. The result was calculated with the following
archives:

| Archive | MD5 in the data record |
|---|---|
| `RE1-OB.zip` | `47cce26ed24140e8974e68f9db2a5e9c` |
| `RE1-TT.zip` | `48a26925ce47fd4bcfbedbae4f31475b` |
| `RE1-SS.zip` | `d2b15cbd3bb3cf6ec5f3cc65f7fac225` |
| `RE2-SS.zip` | `bd747a8fc7c5be00c613e13fbf9dd74b` |
| `RE3-SS.zip` | `467964eddb2a4fef4d6486c4679e749b` |

## Recordings of RCABench (2026-12-31)

### Data

RCABench, the dataset of
[Rethinking the Evaluation of Microservice RCA with a Fault Propagation-Aware Benchmark](https://doi.org/10.5281/zenodo.17105974)
by Aoyang Fang, Songhan Zhang, Yifan Yang, Haotong Wu, Junjielong Xu, Xuyang Wang, Rui Wang, Manyi
Wang, Qisheng Lu and Pinjia He
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)). It contains 1,422 recordings of the
application Train Ticket, each with one fault. Events were created from the metrics and the calls
between the services. The authors do not endorse this project. The recordings are not part of this
repository.

| Part | Recordings |
|---|---|
| writing the rules | 140 |
| check of the rules, and changes after the check | 290 |
| evaluation | 992 |

- The SHA-256 hash of the name of a recording defines its part. One recording that was used before
  the parts were defined belongs to the first part.
- Of the 992 recordings, 253 have one correct service. The other 739 have two, because their fault
  is in the calls between two services. For these recordings, each of the two services is correct.

### Procedure

1. The rules, the conversion, the limits of the metrics and the topology were merged before the
   evaluation (commit `95bd0e1`, hash of the rules `40153964019f8b6f`, hash of the topology
   `ece66e66bf2a15dd`).
2. The thresholds below were defined before the 290 recordings of the check were read.
3. The weight of restarts and failed calls was changed after the check. The 430 recordings of the
   first two parts are not included in the result.
4. Before the evaluation, only the names of the 992 recordings had been read.
5. The evaluation was run once. All 992 recordings were converted.

The rules were changed after the evaluation, and the 992 recordings were used for the change. The
result applies only to the commit `95bd0e1`.

### Result

The result is the cause of the first incident in the report. The time of the fault is not used. This
differs from the previous sections, in which the known time selects the incident. A tie, a recording
without an incident and a recording without events are counted as incorrect. The three methods for
comparison use neither rules nor a topology.

| Method | Correct cause |
|---|---|
| rules, first incident | 865 of 992 (87.2%) |
| first of all events | 716 of 992 (72.2%) |
| service with the largest weight of its events | 677 of 992 (68.2%) |
| service with the largest change | 483 of 992 (48.7%) |

| Metric | Threshold | Result | |
|---|---|---|---|
| correct cause | at least 80% | 87.2% | reached |
| correct cause | more often than each of the three methods, with a 95% interval of the difference above 0 | see below | reached |

The recordings of one pair of service and fault are similar. The intervals are therefore calculated
by drawing the 488 pairs again at random with replacement. 95% of the results of the rules are
between 84.7% and 89.5%.

| Difference of the rules to | Percentage points | 95% interval | Only the rules correct | Only the other method correct |
|---|---|---|---|---|
| first of all events | 15.0 | 11.7 to 18.4 | 198 | 49 |
| largest weight | 19.0 | 14.4 to 23.5 | 246 | 58 |
| largest change | 38.5 | 33.8 to 43.1 | 425 | 43 |

| Recordings | Number | Rules | First event | Largest weight | Largest change |
|---|---|---|---|---|---|
| one correct service | 253 | 233 (92.1%) | 165 (65.2%) | 147 (58.1%) | 80 (31.6%) |
| two correct services | 739 | 632 (85.5%) | 551 (74.6%) | 530 (71.7%) | 403 (54.5%) |
| pair of service and fault also in the first two parts | 508 | 470 (92.5%) | 373 (73.4%) | 331 (65.2%) | 225 (44.3%) |
| pair only in the evaluation | 484 | 395 (81.6%) | 343 (70.9%) | 346 (71.5%) | 258 (53.3%) |

- The rules are correct less often for the pairs that were not used for writing or for the check. For
  these pairs, 95% of the results are between 77.4% and 85.5%, and the difference to the first event
  is between 6.0 and 15.5 percentage points.

| Fault | Number | Rules | First event | Largest weight | Largest change |
|---|---|---|---|---|---|
| stopped container | 84 | 78 (92.9%) | 56 (66.7%) | 46 (54.8%) | 24 (28.6%) |
| resource load (`stress`) | 119 | 114 (95.8%) | 78 (65.5%) | 68 (57.1%) | 34 (28.6%) |
| changed HTTP request or response | 371 | 344 (92.7%) | 301 (81.1%) | 233 (62.8%) | 163 (43.9%) |
| aborted HTTP request or response | 71 | 60 (84.5%) | 54 (76.1%) | 39 (54.9%) | 27 (38.0%) |
| delayed HTTP request or response | 125 | 103 (82.4%) | 102 (81.6%) | 122 (97.6%) | 103 (82.4%) |
| network | 171 | 125 (73.1%) | 94 (55.0%) | 136 (79.5%) | 110 (64.3%) |
| exception, changed result or delay in a method | 50 | 41 (82.0%) | 30 (60.0%) | 33 (66.0%) | 22 (44.0%) |
| changed clock | 1 | 0 | 1 | 0 | 0 |

- For delayed HTTP requests and for faults of the network, the service with the largest weight is
  correct more often than the rules.

With the definitions of the previous sections, the first cause of the incident of the fault is
correct for 830 of 992 recordings (83.7%). The first event of the same incident is correct for 715 of
992 (72.1%), and the groups by time for 715 of 992 (72.1%).

### Incorrect results

| Reason | Number |
|---|---|
| no event on a correct service since the fault | 48 |
| the correct service has an event, but is not a cause | 37 |
| the correct service is the first cause of another incident | 34 |
| the correct service is a further cause of the first incident | 8 |

- Changed rules cannot find the cause for the 48 recordings without an event on a correct service.
- For 49 of the 127 recordings, the first of all events is correct.

### Limits

- The faults were created on purpose in a test environment with artificial requests. They are not
  failures of a production system.
- All recordings are of one application. The rules were also written with recordings of another
  version of the same application, and all services with a fault in the evaluation also occur in the
  first two parts. The result does not show how often the rules are correct for other applications.
- For 739 recordings, one of two services is sufficient, which is easier for all methods.
- The first three minutes of a recording define the usual values. The faults start after four
  minutes. The exception is one recording, whose fault starts after one minute. It is included in the
  result, and all methods are incorrect for it, because it has no events.
- The weights in the rules were selected with the first two parts and the recordings of the previous
  sections.
- The known causes were read after the evaluation to describe the incorrect results. The
  recordings are not used to evaluate changed rules.

### Reproduction

```sh
git checkout 95bd0e1
python3 crates/chainette-eval/scripts/rcabench.py --part evaluation <archive> <output>
cargo run --release -p chainette-eval -- application \
  --rules crates/chainette-eval/rules/application.yaml \
  --topology crates/chainette-eval/topologies/train-ticket-rcabench.yaml \
  --usual-time 3 <output>/*/*
```

The MD5 hash of the archive `rcabench-absolute_anomaly.tar.gz` is
`96d32ae290e06be7d4e251be02b36cb8`.

## Recordings of OpenRCA 2.0 (2026-12-31)

### Data

[OpenRCA 2.0](https://huggingface.co/datasets/anon-ops/ops-lite) (revision `581eba3`, Apache-2.0).
The publisher is anonymous, and the dataset does not refer to a published article. Two of its three
applications are used, Hotel Reservation and the OpenTelemetry Demo. Neither of them was used for
writing the rules for applications. Events were created from the metrics and the calls between the
services. The recordings are not part of this repository.

| Part | Hotel Reservation | OpenTelemetry Demo | All |
|---|---|---|---|
| writing the conversion and the topologies | 26 | 7 | 33 |
| evaluation | 122 | 25 | 147 |

- The SHA-256 hash of the name of a recording defines its part.
- The 147 recordings contain 37 different pairs of service and fault. One pair, a network delay of the
  service `search` in Hotel Reservation, has 37 recordings.
- Seven recordings have several faults. For these recordings, one correct cause is sufficient.

### Procedure

1. The rules were not changed for this dataset (hash of the rules `3a24d3929553dc88`). They are the
   rules of version 0.7.0 with one additional rule, which was written with RCABench.
2. The conversion, the topologies (hashes `106a3387bca6e715` and `00b0f46afb8fc2c1`), the script for the
   comparison and the thresholds were merged before the evaluation (commit `e5d5b58`).
3. The usual time and the third threshold were defined after the 33 recordings of the first part had
   been read. The other two thresholds were defined before the recordings were read.
4. The evaluation was run once. All 147 recordings were converted.

### Result

Two of the three thresholds are not reached. As in the previous section, the result is the cause of
the first incident, and the time of the fault is not used.

| Threshold | Result | |
|---|---|---|
| correct cause for at least 80% of the recordings | 120 of 147 (81.6%) | reached |
| correct more often than each of the three methods, with a 95% interval of the difference above 0 | only for the largest change | not reached |
| without stopped containers, correct more often than each of the three methods | 40 of 61, largest weight 41 of 61 | not reached |

| Recordings | Number | Rules | First event | Largest weight | Largest change |
|---|---|---|---|---|---|
| all | 147 | 120 (81.6%) | 89 (60.5%) | 112 (76.2%) | 89 (60.5%) |
| all except the pair with 37 recordings | 110 | 90 (81.8%) | 89 (80.9%) | 83 (75.5%) | 77 (70.0%) |
| Hotel Reservation | 122 | 111 (91.0%) | 75 (61.5%) | 104 (85.2%) | 80 (65.6%) |
| OpenTelemetry Demo | 25 | 9 (36.0%) | 14 (56.0%) | 8 (32.0%) | 9 (36.0%) |
| stopped container | 86 | 80 (93.0%) | 76 (88.4%) | 71 (82.6%) | 68 (79.1%) |
| other faults | 61 | 40 (65.6%) | 13 (21.3%) | 41 (67.2%) | 21 (34.4%) |
| pair of service and fault also in the first part | 95 | 86 (90.5%) | 54 (56.8%) | 81 (85.3%) | 60 (63.2%) |
| pair only in the evaluation | 52 | 34 (65.4%) | 35 (67.3%) | 31 (59.6%) | 29 (55.8%) |

- The difference to the first event depends on one pair. Without this pair, the rules are correct for
  90 recordings and the first event for 89.
- In the OpenTelemetry Demo, the first event is correct more often than the rules.

The intervals are calculated by drawing the 37 pairs again at random with replacement. 95% of the
results of the rules are between 69.5% and 90.2%.

| Difference of the rules to | Percentage points | 95% interval | Only the rules correct | Only the other method correct |
|---|---|---|---|---|
| first of all events | 21.1 | -5.0 to 46.0 | 37 | 6 |
| largest weight | 5.4 | -4.7 to 15.9 | 14 | 6 |
| largest change | 21.1 | 6.5 to 32.5 | 33 | 2 |

A recording with faults of several kinds is included in the row of each kind.

| Fault | Number | Rules | First event | Largest weight | Largest change |
|---|---|---|---|---|---|
| `PodFailure` | 82 | 78 (95.1%) | 74 (90.2%) | 70 (85.4%) | 67 (81.7%) |
| `NetworkDelay` | 46 | 34 (73.9%) | 2 (4.3%) | 33 (71.7%) | 14 (30.4%) |
| `NetworkPartition` | 9 | 2 (22.2%) | 4 (44.4%) | 5 (55.6%) | 2 (22.2%) |
| `MemoryStress` | 5 | 5 | 5 | 5 | 5 |
| `CPUStress` | 4 | 4 | 4 | 4 | 4 |
| `PodKill` | 3 | 2 | 1 | 1 | 1 |
| `NetworkCorrupt` | 2 | 0 | 1 | 0 | 0 |
| `ContainerKill` | 1 | 0 | 1 | 0 | 0 |
| `NetworkLoss` | 1 | 0 | 0 | 0 | 0 |
| average in which each kind has the same weight | 9 kinds | 50.9% | 58.0% | 49.6% | 40.9% |

| Further measurement | Result |
|---|---|
| recordings with an incident in the 5 minutes before the fault | 0 of 147 |
| recordings with an event in the 5 minutes before the fault | 4 of 147 |
| recordings with several faults, all of which are causes of incidents | 4 of 7 |
| recordings with an incident whose cause is neither correct nor `optional` | 17 of 147 |

The rules of version 0.7.0 are correct for 119 of the 147 recordings (81.0%) and reach the same
threshold.

### Incorrect results

| Reason | Number |
|---|---|
| no events | 3 |
| events, but no incident | 8 |
| incidents, but the correct service is not a cause | 12 |
| the correct service is the cause of another incident | 3 |
| tie with an incorrect service | 1 |

- 16 of the 27 incorrect results are from the OpenTelemetry Demo, among them all 8 recordings with
  events and without an incident. For 4 of these 8 recordings, the first of all events is correct.
- 7 of the 11 incorrect results of Hotel Reservation belong to the pair with 37 recordings. They have
  at most two events.

### Limits

- The faults were created on purpose in test environments with artificial requests. They are not
  failures of a production system.
- Most recordings are of one application, and 86 of 147 contain a stopped container. The total share
  therefore mainly describes these recordings. The share for the OpenTelemetry Demo is based on only
  25 recordings.
- All recordings are of applications that consist of services. The result does not describe other
  domains.
- The known causes were created by the publisher of the dataset and were not checked.
- The known causes were read after the evaluation to describe the incorrect results. The
  recordings are not used to evaluate changed rules.

### Reproduction

```sh
git checkout e5d5b58
python3 crates/chainette-eval/scripts/openrca2.py --part evaluation <dataset> <output>
for application in hotel-reservation opentelemetry-demo; do
  cargo run --release -p chainette-eval -- application \
    --rules crates/chainette-eval/rules/application.yaml \
    --topology crates/chainette-eval/topologies/$application.yaml \
    --usual-time 4 <output>/$application/*/* > $application.txt
done
python3 crates/chainette-eval/scripts/compare_openrca2.py \
  <dataset> hotel-reservation.txt opentelemetry-demo.txt
```

With the option `--before-fault`, `openrca2.py` converts the time before the fault.

## Synthetic records of orders, invoices and payments (2027-01-01)

### Data

[FinRCA-Bench](https://github.com/PratikGhawate/FinRCA-AI-Bench) by Pratik Ghawate
([article](https://arxiv.org/abs/2608.18534), commit `76c93ec`, MIT License) contains synthetic
tables of purchase orders, invoices, approvals, payments, bank transactions and journals.
A case is one record, such as an invoice or a payment. It either has one of 15 causes or is correct.
Correct cases include records that look unusual, such as a payment with a bank fee that has a
journal. The tables are not part of this repository.

| Part | Cases | Use |
|---|---|---|
| `train` | 1,192 | writing the rules and the conversion |
| `validation` | 416 | one check, without a change afterwards |
| `test` | 439 | evaluation |
| `challenge_test` | 203 | further evaluation |

No vendor and no record of a case occurs in two parts.

Each record of a table is one event, and the lines of a journal are one event. The conversion uses
only the fields of one record, the approval limit of an employee and the status of a payment.
Comparisons between records are part of the rules. The following fields state the cause or are very
close to it, and the events do not contain them: the audit log, comments and memos, reasons for
changes, source systems, references to duplicates, the invoice status `received`, the settlement
status `failed` and the bank status `returned`.

### Procedure

1. The rules, the conversion and the thresholds were written with `train`. The thresholds were
   defined before the cases of the other parts were read.
2. `validation` was evaluated once. All 416 cases are correct, and nothing was changed afterwards.
3. The hashes of the rules, the conversion, the script for the result and the program were recorded.
4. `test` and `challenge_test` were evaluated once, with the complete tables in one run of 94,506
   events. The rules receive neither the list of the cases nor the names of the causes.

### Result

The result for a case is the kind of the event that the rules create for its record. A record without
a created event is counted as correct. At the closing date, a provisional result is used if there is
no other result. All thresholds are reached.

| Threshold for `test` | Result | |
|---|---|---|
| at least 90% of the cases assigned correctly | 439 of 439 (100%) | reached |
| more often than the published rules of the dataset, with p < 0.05 in the exact McNemar test | 66 cases only with these rules, 0 only with the published rules | reached |
| a cause for at most 5% of the correct records | 0 of 144 | reached |
| at least 80% for each of the 15 causes | 100% for each | reached |

All 203 cases of `challenge_test` are also assigned correctly. If the cases were independent, the lower
limit of the 95% interval would be 99.2% for `test` and 98.2% for `challenge_test`.

The dataset contains the results of a program with fixed rules and of a trained model for the same 439
cases.

| Cases | Number | These rules | Published rules | Published model |
|---|---|---|---|---|
| all | 439 | 439 | 373 (85.0%) | 419 (95.4%) |
| with a cause | 295 | 295 | 291 (98.6%) | 287 (97.3%) |
| correct records | 144 | 144 | 82 (56.9%) | 132 (91.7%) |

- Most of the difference to the published rules is due to the correct records. For 50 of them, the
  published rules report that the evidence is not sufficient, which is counted as incorrect. Without
  these 50 cases, they are correct for 373 of 389.
- For the cases with a cause, the three methods differ by at most 8 of 295.

| Further measurement | `test` | `challenge_test` |
|---|---|---|
| cases with several results | 0 | 0 |
| records that the dataset lists as evidence and that are part of the result | 551 of 1,050 (52.5%) | 257 of 446 (57.6%) |

- Of the 499 missing records of evidence in `test`, 189 are entries of the audit log, which the rules do
  not receive.
- 15 of the 1,703 created events do not belong to a case of any part. They are payments for which no
  approval reaches the amount of the invoice. The dataset does not list them.

### Removed rules and changed limits

- Without one rule, only cases of its own cause are assigned incorrectly. Without one of the three
  rules `card-payment-not-in-bank`, `check-payment-not-in-bank` and `debit-above-payment`, the result
  for `test` does not change.
- If one limit is doubled, the results for `test` and `challenge_test` do not change.
- If one limit is halved, the following results for `test` change:

| Limit | Half | Correct cases of `test` |
|---|---|---|
| `ach_clearing`, time until a transfer is in the bank | 4 days | 411 |
| `check_clearing`, time until a check is in the bank | 9 days | 416 |
| `record_period`, longest time between related records | 300 days | 426 |
| `price_tolerance`, accepted difference of a price | 1% | 432 |

### Limits

- The records were created by a generator. It creates each cause in one way, with a few variants, and
  all parts contain the same variants. The rules were written with cases of the same generator. A
  result of 100% shows that the rules can express these comparisons. It does not show how often they
  are correct for real records.
- The limits depend on the company. The clearing times and the accepted difference of 2% are based on
  the configuration of the dataset.
- The dataset describes purchases and payments to vendors. It does not contain settlements between a
  marketplace and its sellers.
- The published rules and the published model received other data. Both can use some entries of the audit
  log.
- The 2,250 cases are not used to evaluate changed rules.

### Reproduction

The evaluation used the program of the commit `d38d2a7` and the following files, which were added to this
repository after the evaluation without a change.

| File | SHA-256 |
|---|---|
| `scripts/finrca.py` | `ff92b4cbe0f6b800e1e722fe49785bdf261cae56e8a58c128dad1c869e6a07d8` |
| `rules/settlement.yaml` | `ffa551b98d32e97e2bee769e9cb58100909a32a3019cea11f12d323979f13ab5` |
| `scripts/score_finrca.py` | `74d4008dae9dfa94ac4f68f6c139f0cc817660f2d6f045b4bf3efe630d01cf7c` |
| events created from `full` | `ee5772324d69c2c37771817ecd3965e5699a613c98923652933037143ffb30d2` |

```sh
python3 crates/chainette-eval/scripts/finrca.py <dataset>/data/benchmark/full > events.jsonl
cargo run --release -p chainette-cli -- run --json --as-of 2026-06-30T23:59:59Z \
  --rules crates/chainette-eval/rules/settlement.yaml events.jsonl > result.json
python3 crates/chainette-eval/scripts/score_finrca.py \
  <dataset>/data/benchmark/test/rca_ground_truth.jsonl result.json
```
