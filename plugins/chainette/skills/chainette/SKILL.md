---
name: chainette
description: Write, validate, debug and test correlation rules for chainette, which combines classified events into incidents and determines their causes. Use this skill whenever the user wants to correlate events or alerts with chainette, writes or edits a chainette rule or topology file, asks why events are not combined, why a rule does not match or why an incident has the wrong cause, or runs `chainette check`, `run`, `explain` or `test`, even if they only provide example events and describe which of them belong together.
---

# chainette

chainette applies correlation rules to classified events and returns incidents with
their causes. It uses three kinds of input:

- **events**: one JSON object per line with `id`, `at`, `kind` and `entity`
- **topology**: links between entities and groups of entities, in YAML
- **rules**: which events belong together, in YAML, as one file or as a directory with
  several files

The result is determined by the rules only. The task of the agent is to write and
correct the rules, and to confirm the result with the command.

## Preparation

Run `chainette --version`. If the command is not installed, tell the user that
`cargo install chainette-cli` installs it, and do not install it without their
consent.

Read [references/INDEX.md](references/INDEX.md) first. It lists every operation with an
example, the time at which the operation is decided, the first version that supports it, and a
link to its section. The format has a fixed set of keys, and an unknown key is an error.

Then read only the linked sections of [references/RULES.md](references/RULES.md) and
[references/CLI.md](references/CLI.md) for the operations that the task requires. Both files are
long, and a search for the heading of a section finds its position. Before writing the first
rule, also read the sections `events`, `relate`, `time` and `cause and emit` of
`RULES.md`.

Do not use an operation whose first version is later than the installed version.

## Workflow

### 1. Collect example events and links

Determine the following from the user or from their data:

- 5 to 30 events that include at least one complete case, and events that must not
  be part of it
- the events that belong together, and the event or entity that is the cause
- the links between the entities, such as `web uses db` or `pump supplies press`, and
  groups such as sites or production lines
- the longest expected time between the cause and its effects
- events that are normal and require no explanation

chainette does not parse or classify logs. If the user has raw logs, the events have to
be created first. Do not add links or time limits that neither the user nor the data
confirms. State each assumption.

Write the correct result into `expected.yaml` before writing the rules. An expected
result that is copied from the output confirms only that the output does not change:

```yaml
as_of: 2026-01-05T11:00:00Z
incidents:
  - causes: [{ id: e1 }]
    events: [e2, e3]
unexplained: [e4]
```

Only the given keys are compared. Lists are compared completely, so `causes` must
contain all possible causes in the order of their rank. The section `test` in
[references/CLI.md](references/CLI.md#test) describes the form of findings (`created`),
pending rules and ids.

### 2. Write the rules

Select the form of each rule by its statement:

| Statement | Form |
|---|---|
| A causes B | `cause: a`, with `count: { gte: 1 }` on the entry for B |
| N events of one kind occur within a time | `count: { gte: N }` with `span`, and `emit` |
| A occurs without B | `count: 0` on the entry for B, and `emit` |
| a failure separates entities from the network | `cut_off`, with `origins` in the topology |
| the cause may not send an event | `silent: allowed` on the entry of the cause |
| a value deviates from similar entities | `value` with `peers` |

Write one rule for each statement. A rule can use the events that another rule creates
with `emit`, and causes are combined across rules. Give each rule an `id` that describes
its statement, because the result refers to it.

If there is a directory with rule files, run `chainette check` on the directory before
adding a rule. The output lists the files with their name, description and owner. Add the
rule to the file with the same subject. If no file is suitable, create a file with `meta`:

```yaml
meta:
  type: rules
  name: Disk load
  description: Slow responses after a disk peak
  owner: infrastructure
```

`context` and `ignore` apply to the rules of all files in the directory. Tell the user
before changing them. After changing a rule, increase its `version`. Store the topology,
the events and the expected result outside the directory.

### 3. Validate the rules

```sh
chainette check --rules rules.yaml --topology topology.yaml
```

Always include the topology if there is one. Without it, unknown link kinds and group
kinds are not reported.

### 4. Apply the rules

```sh
chainette run --rules rules.yaml --topology topology.yaml --as-of 2026-01-05T11:00:00Z events.jsonl
```

Set `--as-of` to the time up to which the events are complete. The default is the time
of the latest event, and time limits that end later are not decided. An event in the
future is an error if `--as-of` is omitted. Use `--html <file>`
to write a report for a person. Use `--json` to
process the result with a program.

### 5. Explain unexpected results

Read the lines that start with `warning:` first. They name entities that the topology
does not contain, numbers that are given as texts, and values that no event has. Tell the
user about each warning that remains.

Do not change a rule before the reason is known:

```sh
chainette explain --rules rules.yaml --topology topology.yaml --rule overload-slows-users events.jsonl e1 e2
```

The output lists the conditions in order up to the first condition that failed.

| Result | Possible reason |
|---|---|
| an event is unexplained | `explain` with the ids of the cause and the event names the failed condition |
| a rule is listed as pending | a time limit ends after `--as-of` |
| an incident has the wrong cause | another cause explains more events. An additional rule can relate further events to the correct cause |
| an incident is tied | the events do not distinguish the causes. Report the tie to the user, or add a rule for further events |
| unrelated events are combined | `same` uses a value that many events share. Exclude it with `ignore`, or reduce the time limit |
| a rule is skipped | it requires too many comparisons. Add a more specific relation or a shorter time limit before increasing the limit |

### 6. Test the result

```sh
chainette test --rules rules.yaml --topology topology.yaml events.jsonl expected.yaml
```

The exit status is 0 if the result is as expected and 3 if it differs. If the test
fails, correct the rules. Change `expected.yaml` only if the expectation was wrong, and
tell the user about it. Repeat the test after each change of a rule, and add the events
of each corrected error to the example.

At the end, tell the user which assumptions the rules contain, in particular the time
limits, and which events remain unexplained.

## Frequent errors

- **Direction of a link.** With `[web, uses, db]`, the relation is
  `{ linked: uses, from: web_event, to: db_event }`, also if `db` is the cause. The
  direction of `relate` follows the link, and the direction of `time` follows the time.
- **Same entity.** `linked` does not match events at the same entity. This case requires
  a separate rule with `{ same: entity, of: [a, b] }`.
- **`count` on the cause.** The entry in `cause` must not have a `count`. Create an event
  from the repeated events with `emit`, and use it as the cause.
- **Time of a created event.** A created event has the time at which all conditions were
  satisfied, which can be later than its first event. If other rules compare the time at
  which the situation began, set `at` in `emit` to the entry of this event.
- **Effects without `count`.** Without `count`, a rule with `emit` creates one event for
  each matching event. Use `count: { gte: 1 }` if one result is required.
- **Missing time limit.** `time` must connect all entries. An entry that is alone in a
  rule requires `span` if it has a `count`.
- **Order of events.** `{ from: a, to: b, max: 10m }` does not accept `b` before `a`. If
  the clocks differ, set a negative `min`.
- **Durations.** `90m` is valid. `1h30m` and `1.5h` are not.
- **Texts and numbers.** `"17"` and `17` are different values. `value` and `sum` accept
  numbers only.
- **Values of created events.** A created event contains only the values listed in
  `keep`. A later rule cannot use other values.
- **Time of created events.** A created event has the time at which all conditions were
  satisfied. For `count: { gte: 3 }`, this is the time of the third event. An effect that
  occurs before this time requires a negative `min`.
- **Conditions without a key**, such as the difference or the ratio of two values, require a
  Rust function, which the command does not support. Compute the condition before the
  events are passed to chainette, or tell the user about the limitation.

## Example

A database with a high load slows down the web servers that use it.

```yaml topology
dependent: { uses: from }
links:
  - [web-1, uses, db-1]
  - [web-2, uses, db-1]
  - [web-3, uses, db-2]
```

```yaml rules
rules:
  - id: overload-slows-users
    events:
      - { as: overload, kind: cpu_high }
      - { as: slow, kind: slow_response, count: { gte: 1 } }
    relate:
      - { linked: uses, from: slow, to: overload }
    time:
      - { from: overload, to: slow, max: 10m }
    cause: overload
```

```json events
{"id": "e1", "at": "2026-01-05T10:00:00Z", "kind": "cpu_high", "entity": "db-1"}
{"id": "e2", "at": "2026-01-05T10:03:00Z", "kind": "slow_response", "entity": "web-1"}
{"id": "e3", "at": "2026-01-05T10:04:00Z", "kind": "slow_response", "entity": "web-2"}
{"id": "e4", "at": "2026-01-05T10:05:00Z", "kind": "slow_response", "entity": "web-3"}
```

```yaml expected
as_of: 2026-01-05T11:00:00Z
incidents:
  - causes: [{ id: e1 }]
    events: [e2, e3]
unexplained: [e4]
```

`e4` is unexplained because `web-3` uses `db-2`.
