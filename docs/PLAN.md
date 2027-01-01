# Plan

chainette provides components for correlation rules instead of a fixed list of
rule types. Event kinds, tags, links, groups and value names are defined by the
user. The library contains no names from a specific domain.

## Rule components

| Component | Purpose | Keys |
|---|---|---|
| Events | selection of events | `kind`, `kinds`, `tag`, `tags` |
| Relation | relation between events | `same`, `different` and `shared` (entity, group kind or value), `linked`, `cut_off`, `value`, `sum` |
| Time | order and time limits | `from`, `to`, `min`, `max` |
| Comparison | number of events, numeric limits and comparison with a group | `count`, `sum`, `value`, `peers`, `span` |
| Result | created event or causal link | `emit` or `cause` |

`count: 0` requires the absence of an event. `silent: allowed` accepts a cause
without an event. `value` compares a number with a limit, with the median of a
group or with a number of another event. `sum` compares the sum of several events
with a minimum or with a number of another event.

```yaml
- id: coolant-loss-overheats
  events:
    - { as: c, kind: coolant_pressure_low }
    - { as: h, kind: spindle_overheat, count: { gte: 1 } }
  relate: [{ linked: supplies, from: c, to: h }]
  time: [{ from: c, to: h, max: 15m }]
  cause: c

- id: paid-not-shipped
  events:
    - { as: p, kind: paid }
    - { as: s, kind: shipped, count: 0 }
  relate: [{ same: order_id, of: [p, s] }]
  time: [{ from: p, to: s, max: 48h }]
  emit: { kind: shipment_overdue, entity: p }
```

`first_match` contains an ordered list of rules, of which only the first match has a
result for an event. `exceptions` excludes results by entity, value or period. The report
lists the excluded results with a reason. `unique_match` reports rules that match the same
event although they are intended to exclude each other. `provisional` lists a result before a later event
can no longer prevent it.

The rule format has no expression language. Conditions that the components do not
support are implemented as Rust functions and registered by the application.

## Processing

1. The application provides entities, links, groups and rules. Unknown keys,
   undefined names and circular rules are reported as errors.
2. The application provides events with a kind, an entity, a time and values.
3. Each rule selects events and evaluates relations, time limits and
   comparisons. A rule with an absent event remains pending until the time limit
   has passed.
4. `emit` creates an event for other rules. `cause` links a cause to its
   effects.
5. The events reachable from a cause form an incident.
6. If several causes explain the same event, the cause that explains more events
   is selected. With equal counts, a cause with an event is preferred to a cause
   without an event, and `prefer_largest` compares a value of the causes. With
   `weights`, the total weight of the events replaces their number. The
   remaining causes are reported as a tie.
7. The report contains incidents, findings, provisional results, pending rules and
   unexplained events, with the corresponding rules and paths.

Only rules create links. The count in step 6 selects between existing causes.
After a late event, the report is computed again from all events. The order of
arrival has no effect on the result.

## Rule development

New situations are covered by rule files without changes to the library. The
following support is provided for rule authors:

| Requirement | Provided by |
|---|---|
| Reference | `docs/RULES.md` with tested examples |
| Validation | errors with line numbers for unknown keys and undefined names |
| Tests | comparison of events and expected results with the output of the rules |
| Explanation | satisfied and failed conditions for given events |

Acceptance criterion: a person who has read only `docs/RULES.md` writes
rules for a domain that is not part of the examples, and the rules produce the
expected results. The first trial takes place in step 3.

## Command line

`chainette-cli` applies a rule file, or a directory with rule files, without Rust code
and returns the same results as the library:

```text
chainette run --rules rules.yaml --topology topology.yaml events.jsonl
```

The other commands are `check`, `test` and `explain`. [CLI.md](CLI.md) describes
the commands and the file formats. Functions cannot be registered on the command
line. Conditions that the components do not support
are computed in advance and represented by a separate event kind.

## Repository

| Path | Content | Added in |
|---|---|---|
| `crates/chainette` | library | step 1 |
| `crates/chainette-cli` | `chainette` command, and the parts that the service also uses | step 5 |
| `crates/chainette-server` | HTTP service | step 7 |
| `docs/RULES.md` | reference for rule and topology files | step 2 |
| `docs/CLI.md` | reference for the command line, event files and results | step 5 |
| `docs/SERVER.md` | reference for the HTTP service | step 7 |
| `docs/NAMES.md` | names that are in use, and rules for new names | step 7 |
| `docs/PERFORMANCE.md` | time and memory for the examples and for synthetic events | step 7 |
| `docs/EVALUATION.md` | results of evaluations with known causes | step 8 |
| `plugins/chainette` | instructions for AI agents, with copies of `docs/RULES.md` and `docs/CLI.md` | step 7 |
| `examples/` | synthetic rules, events and expected results from five domains | step 3 |
| `crates/chainette-eval` | conversion of datasets, rules, metrics and baselines (not published) | step 8 |

Directories and modules are added in the step that requires them.

## Modules

A module depends only on modules in the rows above.
`scripts/module_direction.py` verifies the dependencies in CI.

| Module | Content |
|---|---|
| `errors` | list of errors returned by a check |
| `event` | events, kinds, tags, values, entity ids, timestamps |
| `event_file` | events in JSON Lines format (feature `json`) |
| `topology` | entities, links, groups, reachability |
| `impact` | lost, dependent and rerouted entities |
| `budget` | limit for the comparisons of a rule |
| `rules` | rule components and their validation |
| `file` | rule and topology files (feature `yaml`) |
| `report` | incidents, findings, provisional results, pending rules, excluded results, unexplained events |
| `delay` | time between a created event and the decision to create it |
| `indexed` | events with their positions by kind and by tag, and with numbers for their values |
| `select` | selection of events by kind, tag and value |
| `threads` | evaluation of independent items on several threads |
| `warnings` | conditions that events cannot satisfy because of their data, and rules that match the same event |
| `matched` | events of a match, which refer to a common list |
| `matching` | combinations of events that satisfy a rule |
| `causes` | traversal of links and selection between causes |
| `ids` | ids of created events and causes without an event |
| `once` | events that only one match of a rule can use |
| `correlate` | application of the rules and creation of the report |
| `explain` | satisfied and failed conditions for given events or for a result |
| `diff` | differences between two reports |
| `json` | serialization of the report, of explanations and of differences (feature `serde`) |

## Steps

Version 0.1 contains steps 1 to 5 and `sum`. Version 0.2 completes step 6, and
version 0.3 contains the features of step 7. Version 0.4 improves the use as a library and
the handling of errors. Version 0.5 adds the HTTP service and the
differences between two reports. The remaining steps follow in later minor releases.

1. Events, topology, rules and validation
2. Rule and topology files, `docs/RULES.md`, test with a complete set of network
   rules
3. Selection, relations, time limits, `count`, `emit` and `ignore`, and
   a first trial with an author who has read only the reference
4. `cause`, selection between causes, causes without events
5. Command line with `run`, `check`, `test` and `explain`
6. `sum`, comparison with a group, pending rules, registered functions
7. Impact and limits for comparisons
8. Evaluation on synthetic networks and on independent data, comparison of two
   rule versions

## Out of scope

- calculations with the values of events, and comparison of durations between events
- simultaneous failure of several entities in `cut_off` and in the impact
- comparison of an entity with its own history, which requires stored data
- incremental processing of single events
- persistent incident identifiers across runs
