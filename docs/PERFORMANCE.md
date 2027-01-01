# Processing time

This document contains the time and the peak memory of `chainette run` for the examples and for up
to 373,000 synthetic events. 100,000 events at 500 entities within one day require 0.7 s and
about 200 MB with ten rules.

## Conditions

- Apple M4 with 16 GB of memory, Rust 1.96.0, version 0.6.0 (2026-12-30).
- The time includes the start of the command, reading the files and writing the report as JSON to
  a file.
- Each value is the median of 11 runs after one run that is not counted. The range contains all 11 runs.
- The default limit of 1,000,000 comparisons for each rule applies.
- One thread evaluates the rules, except in the sections [threads](#threads) and
  [processes with many steps and branches](#processes-with-many-steps-and-branches).

## Workload

[`scripts/timing.py`](../scripts/timing.py) creates the events, the topology and the rules. Each
call creates the same files.

- The events are distributed evenly over one day and over the entities, with ten kinds. The
  events are independent of each other, so that all incidents are coincidences.
- The entities are web servers, services and databases in racks of about 25. Each web server uses two
  services, and each service uses two databases. Each rack has a switch with two paths to the
  gateway. The switches are additional entities.
- The ten rules use different parts of the rule format, see [rules](#rules).

## Events

500 entities, ten rules:

| Events | Time | Range | Peak memory |
|---|---|---|---|
| 10,000 | 0.074 s | 0.072 to 0.074 s | 27 MB |
| 25,000 | 0.164 s | 0.162 to 0.168 s | 54 MB |
| 50,000 | 0.331 s | 0.320 to 0.341 s | 102 MB |
| 100,000 | 0.725 s | 0.706 to 0.729 s | 202 MB |

## Entities

100,000 events, ten rules:

| Entities | Time | Range | Peak memory | Incidents | Created events |
|---|---|---|---|---|---|
| 100 | 2.098 s | 2.070 to 2.107 s | 249 MB | 4,149 | 3,540 |
| 500 | 0.712 s | 0.705 to 0.739 s | 201 MB | 6,028 | 7,459 |
| 2,000 | 0.827 s | 0.818 to 0.836 s | 193 MB | 2,302 | 5,619 |
| 10,000 | 1.598 s | 1.575 to 1.607 s | 201 MB | 388 | 4,995 |

- With fewer entities, more events occur at each entity, and a rule compares each event with more
  other events.
- With 10,000 entities, the rule with `cut_off` requires the largest part of the additional time.

## Rules

100,000 events, 500 entities, one rule in each run. The first row is the time for reading the files
and writing the report.

| Rule | Parts | Time | Range | Peak memory |
|---|---|---|---|---|
| `no-matching-event` | none, the rule selects no event | 0.220 s | 0.217 to 0.222 s | 148 MB |
| `restart-loop` | `count` and `span` at one entity | 0.226 s | 0.212 to 0.236 s | 150 MB |
| `disk-peak-without-batch` | absence of an event | 0.279 s | 0.271 to 0.285 s | 165 MB |
| `disk-peak-slows-users` | `linked` with 2 hops, `count` with `distinct` | 0.297 s | 0.291 to 0.302 s | 164 MB |
| `change-causes-errors` | `same: entity` for two entries | 0.274 s | 0.263 to 0.285 s | 159 MB |
| `errors-spread-to-users` | `linked` for two entries | 0.305 s | 0.300 to 0.317 s | 159 MB |
| `errors-in-rack` | `count` and `span` in a group | 0.263 s | 0.261 to 0.265 s | 161 MB |
| `failure-cuts-off` | `cut_off` with a cause without an event | 0.282 s | 0.276 to 0.291 s | 159 MB |
| `load-stands-out` | `peers` | 0.266 s | 0.263 to 0.272 s | 158 MB |
| `large-transfer` | `sum` and `span` | 0.244 s | 0.243 to 0.247 s | 157 MB |
| `change-spreads-in-rack` | `same` for a group, `different` | 0.272 s | 0.268 to 0.275 s | 157 MB |

## Number of rules

20,000 events, 500 entities, the ten rules of the workload and additional rules with other kinds.
The values were measured on 2026-12-31 with the changes of version 0.8.0. `check` only reads the
rules and the topology:

| Rules | `check` | `run` | Range | Peak memory |
|---|---|---|---|---|
| 10 | 0.012 s | 0.122 s | 0.121 to 0.126 s | 43 MB |
| 1,010 | 0.046 s | 0.156 s | 0.154 to 0.162 s | 49 MB |
| 3,010 | 0.117 s | 0.226 s | 0.226 to 0.228 s | 60 MB |

An entry only reads the events of its kinds, or of its tags if it has no kind. Rules that select no
events therefore add little more than the time for reading the rules.

## Threads

[`--threads`](CLI.md) sets the number of threads that evaluate the rules. The first workload has
100,000 events and the ten rules. The others have 20,000 events and 20 or 100 copies of the ten
rules, and each copy uses the events that its own rules create. All have 500 entities. The values
are the median of 5 runs and were measured on 2027-01-01 with the changes after version 0.9.0:

| Rules | Threads | Time | Range | Peak memory |
|---|---|---|---|---|
| 10 | 1 | 0.604 s | 0.582 to 0.621 s | 124 MB |
| 10 | 2 | 0.442 s | 0.439 to 0.455 s | 133 MB |
| 10 | 4 | 0.389 s | 0.388 to 0.393 s | 142 MB |
| 10 | 8 | 0.363 s | 0.362 to 0.366 s | 155 MB |
| 200 | 1 | 0.990 s | 0.982 to 1.013 s | 93 MB |
| 200 | 2 | 0.621 s | 0.618 to 0.631 s | 96 MB |
| 200 | 4 | 0.418 s | 0.411 to 0.423 s | 102 MB |
| 200 | 8 | 0.306 s | 0.303 to 0.312 s | 122 MB |
| 1,000 | 1 | 4.641 s | 4.632 to 4.653 s | 325 MB |
| 1,000 | 2 | 2.829 s | 2.821 to 2.859 s | 328 MB |
| 1,000 | 4 | 1.829 s | 1.817 to 1.838 s | 334 MB |
| 1,000 | 8 | 1.274 s | 1.272 to 1.295 s | 348 MB |

- The report is identical for each number of threads.
- Reading the events, adding the results and writing the report use one thread. A rule also waits
  for the rules that create its events. The time therefore decreases less than the number of threads
  increases.
- The processor has four fast and six slower cores, so that more than four threads add less.

## Processes with many steps and branches

[`scripts/stress.py`](../scripts/stress.py) creates orders that pass through several steps. In each step,
one of several branches applies, and each branch is a rule. Examples of its conditions are a missing
record, an amount that differs by more than a percentage, a late record, a repeated number and a
minimum number of records. The branch of a step depends on the branch of the previous step, and its
rule uses the event that the previous rule created. The rules of a step form a
[`first_match`](RULES.md#first_match) group.

![Processing time by number of steps, branches and orders](images/processing-time.svg)

The column "several" contains the share of the steps in which more than one condition applies, so that the
order of the rules determines the branch. The times are the median of 3 runs and were measured on
2027-01-01 with the changes after version 0.9.0:

| Steps | Branches per step | Rules | Orders | Events | Several | 1 thread | Memory | 10 threads | Memory |
|---|---|---|---|---|---|---|---|---|---|
| 5 | 20 | 100 | 1,000 | 15,587 | 31% | 0.32 s | 50 MB | 0.15 s | 61 MB |
| 10 | 20 | 200 | 1,000 | 30,468 | 32% | 0.65 s | 85 MB | 0.32 s | 101 MB |
| 20 | 20 | 400 | 1,000 | 60,323 | 29% | 1.39 s | 159 MB | 0.68 s | 174 MB |
| 40 | 20 | 800 | 1,000 | 114,231 | 29% | 2.90 s | 297 MB | 1.43 s | 304 MB |
| 80 | 20 | 1,600 | 1,000 | 224,044 | 28% | 6.25 s | 554 MB | 3.24 s | 580 MB |
| 6 | 20 | 120 | 1,000 | 18,621 | 30% | 0.40 s | 58 MB | 0.19 s | 68 MB |
| 6 | 50 | 300 | 1,000 | 21,219 | 60% | 0.83 s | 60 MB | 0.31 s | 77 MB |
| 6 | 100 | 600 | 1,000 | 21,671 | 66% | 1.35 s | 63 MB | 0.47 s | 84 MB |
| 6 | 200 | 1,200 | 1,000 | 21,706 | 65% | 2.45 s | 76 MB | 0.86 s | 97 MB |
| 6 | 500 | 3,000 | 1,000 | 20,941 | 58% | 6.06 s | 138 MB | 2.52 s | 161 MB |
| 6 | 20 | 120 | 2,000 | 37,179 | 31% | 0.85 s | 97 MB | 0.39 s | 126 MB |
| 6 | 20 | 120 | 5,000 | 92,937 | 31% | 2.66 s | 230 MB | 1.04 s | 314 MB |
| 6 | 20 | 120 | 10,000 | 186,537 | 31% | 6.49 s | 523 MB | 2.32 s | 719 MB |
| 6 | 20 | 120 | 20,000 | 372,910 | 31% | 14.71 s | 1,203 MB | 5.13 s | 1,356 MB |
| 20 | 100 | 2,000 | 2,000 | 141,153 | 69% | 10.45 s | 321 MB | 3.57 s | 360 MB |
| 30 | 200 | 6,000 | 1,000 | 102,721 | 64% | 13.60 s | 328 MB | 4.96 s | 362 MB |

- The script calculates the expected branches from the records without the rules. In all cases, each
  order has exactly the expected branch in each step. The records are often exactly at the limits of
  the conditions, or one unit below or above them.
- The data and the rules were created together for this test. It shows how many rules and dependent
  steps can be evaluated, and not how accurate rules are for real records. The accuracy for datasets
  of others is described in [EVALUATION.md](EVALUATION.md).
- The time depends mainly on the number of events and on the number of rules that read the same
  events. Each rule requires fewer than 1,000,000 comparisons, so that no rule is skipped.

## Many events at one entity

All events have the same kind and occur at one entity within 20 minutes. The rule counts the
events within 10 minutes before and after each event.

| Events | Time | Range | Peak memory | Rule |
|---|---|---|---|---|
| 500 | 0.081 s | 0.079 to 0.086 s | 28 MB | applied |
| 1,000 | 0.309 s | 0.303 to 0.316 s | 80 MB | applied |
| 2,000 | 0.278 s | 0.264 to 0.280 s | 19 MB | skipped |
| 8,000 | 0.400 s | 0.395 to 0.413 s | 30 MB | skipped |

The number of comparisons grows with the square of the number of events. With 2,000 events, the
rule exceeds the limit and is listed in the report as skipped. The time and the memory remain
limited, because the rule stops at this point. The section
[skipped rules](RULES.md#skipped-rules) describes how to reduce the number of comparisons.

The following values apply to the same rule and events with
[`max_listed_events: 10`](RULES.md#max_listed_events). They were measured on 2026-12-31 with the
changes of version 0.8.0:

| Events | Time | Range | Peak memory | Rule |
|---|---|---|---|---|
| 500 | 0.011 s | 0.011 to 0.012 s | 9 MB | applied |
| 1,000 | 0.016 s | 0.016 to 0.017 s | 12 MB | applied |
| 2,000 | 0.027 s | 0.027 to 0.029 s | 18 MB | applied |
| 8,000 | 0.094 s | 0.084 to 0.095 s | 54 MB | applied |

The related events are compared once, and each result refers to a part of the same list. The time
and the memory therefore no longer grow with the square of the number of events.

## Examples

| Example | Events | Time | Peak memory |
|---|---|---|---|
| `factory` | 19 | 0.005 s | 6 MB |
| `jobs` | 11 | 0.005 s | 6 MB |
| `network` | 11 | 0.005 s | 6 MB |
| `orders` | 18 | 0.005 s | 6 MB |
| `servers` | 14 | 0.004 s | 5 MB |

## Limits

- The times apply to these rules and events. More matches, longer time limits and more events
  at one entity increase the time.
- The events are synthetic and evenly distributed. Events that occur in bursts require more
  comparisons.
- An application that uses the library does not require the time for reading and writing files.

## Reproduction

```sh
cargo build --release -p chainette-cli
python3 scripts/timing.py examples events entities rules number-of-rules dense threads
python3 scripts/stress.py --threads 1 steps branches orders largest
python3 scripts/stress.py --threads 10 steps branches orders largest
```
