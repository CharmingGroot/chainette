# Plan

chainette offers parts from which rules are built, not a fixed list of rule
types. The engine knows no domain: event types, tags, links, groups and value
names all come from the caller.

## Parts of a rule

| Part | Decides | Keys |
|---|---|---|
| Events | which events take part | `kind`, `kinds`, `tag`, `tags` |
| Relation | how they belong together | `same` (entity, kind of group or value), `linked`, `cut_off` |
| Time | when and in which order | `from`, `to`, `min`, `max` |
| Comparison | how many or how much | `count`, `sum`, `value`, `span` |
| Result | what the rule gives | `emit` or `cause` |

`count: 0` states that an event is absent. `silent: allowed` admits a cause that
sent no event. `value` compares a number with a limit or with the median of the
same group.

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

There is no expression language. A condition the parts cannot state is a Rust
function registered by the caller.

## How it works

1. The caller defines entities, their links and groups, and the rules. An
   unknown key, an unknown name or a cycle between rules is an error.
2. Events arrive with a type, an entity, a time and values.
3. For each rule, the engine selects events and checks relation, time and
   comparison. A rule that waits for an absent event stays pending until its
   time has passed.
4. `emit` creates an event that other rules can use. `cause` links a cause to
   its effects.
5. Links are followed from each cause, and the events they reach form an
   incident.
6. When several causes explain the same event, the one that explains more events
   is chosen. Equal causes are reported as a tie.
7. The report holds incidents, findings, pending rules and unexplained events,
   each with the rules and paths behind it.

Rules alone create links. The count in step 6 only chooses between causes that
rules have already linked. A late event is added and the report is computed
again; the order of arrival does not matter.

## Writing rules without reading the code

A new situation is covered by a rule file, not by a change to the engine. The
person who writes it needs four things, all part of 0.1:

| Need | Provided by |
|---|---|
| Reference | `docs/RULES.md`, where every key has an example that runs |
| Check | errors for unknown keys and names, with the line |
| Test | a file of events and the expected result, run against the rules |
| Explanation | why events were linked, and which condition failed when they were not |

0.1 is accepted when someone who has read only `docs/RULES.md` writes rules for
a domain not covered by the examples and gets the expected result. This is first
tried in step 3, while the format is easy to change.

## Command line

The library needs Rust. `chainette-cli` gives the same results from files, so any
program can use it:

```text
chainette run --rules rules.yaml --topology topology.yaml events.jsonl
```

`check`, `test` and `explain` are the other commands. The command line cannot
register functions. A condition the parts cannot state is computed beforehand
and passed in as an event type.

## Repository

| Path | Content | Added in |
|---|---|---|
| `crates/chainette` | the library | now |
| `crates/chainette-cli` | the `chainette` command | step 5 |
| `docs/RULES.md` | rule and topology file reference | step 2 |
| `examples/` | synthetic rules and events from four domains, with expected results | step 3 |
| `crates/chainette-eval` | datasets, metrics and baselines; not published | step 8 |

Directories and modules are added in the step that needs them.

## Modules

A module uses only modules in the rows above it.

| Module | Content |
|---|---|
| `errors` | the list of errors a check returns |
| `event` | events, types, tags, values, entity ids, timestamps |
| `topology` | entities, links, groups, reachability |
| `rules` | the parts of a rule, checked when built |
| `file` | rule and topology files (feature `yaml`) |
| `report` | incidents, findings, pending rules, unexplained events |
| `matching` | events that satisfy a rule |
| `causes` | following links and choosing between causes |
| `impact` | lost, reroutable and dependent entities |
| `correlate` | the order of rules and the report |
| `explain` | conditions that held or failed for given events |
| `compare` | differences between two reports |

## Steps to 0.1

1. Events, topology, rules and their checks
2. Rule and topology files, `docs/RULES.md`, tested against a complete set of
   network rules
3. Selection, relation, time, `count` and `emit`, with values that never relate
   events and a limit on how many events one value relates, so that a shared
   account or address does not join unrelated events; first trial with a writer
   who has read only the reference
4. `cause`, the choice between causes, and silent causes
5. Command line with `run`, `check`, `test` and `explain`
6. `sum`, comparison with a group, pending rules, registered functions
7. Impact and limits
8. Evaluation on synthetic networks and on data not used to write the rules, and
   comparison of two rule versions

## Not in 0.1

- comparing the values of two events
- comparing an entity with its own past, which needs stored history
- processing events one at a time
- keeping the identity of an incident between runs
