# Command line

`chainette` applies rules to events without Rust code. The results are identical to
the results of the library.

```text
chainette check --rules <path> [--topology <path>] [--settings <file>]
chainette run --rules <path> [options] [events]
chainette test --rules <path> [options] <events> <expected>
chainette explain --rules <path> [options] <events> [id]...
chainette explain --rules <path> [options] --result <id> <events>
chainette diff [--json] <previous> <current>
chainette impact --topology <path> [--json] <entity>...
```

| Option | Commands | Description |
|---|---|---|
| `--rules <path>` | all except `diff` and `impact` | rule file, or directory with [rule files](#rule-files), required |
| `--topology <path>` | all except `diff` | topology file, or directory with [topology files](#rule-files), required for `impact` and if the rules use links or groups |
| `--settings <file>` | all except `diff` and `impact` | file with values that replace the default values of the [settings](RULES.md#settings) |
| `--as-of <time>` | `run`, `test`, `explain` | time up to which the events are complete |
| `--max-comparisons <number>` | `run`, `test`, `explain` | skips each rule that requires more comparisons, 1000000 by default |
| `--threads <number>` | `run`, `test`, `explain` | number of threads that evaluate the rules, by default the number of processors. It has no effect on the result |
| `--skip-invalid` | `run`, `explain` | excludes [invalid lines and events](#invalid-events) |
| `--fail-on-skipped-rules` | `run`, `explain` | returns the [exit status](#exit-status) 4 if a rule is skipped. The output is unchanged |
| `--json` | `run`, `explain`, `diff`, `impact` | prints the result as JSON |
| `--html` | `run` | writes the result to an HTML file |
| `--rule <id>` | `explain` | explains only this rule |
| `--silent <entity>` | `explain` | evaluates the entity as a cause without an event |
| `--result <id>` | `explain` | explains a [created or provisional result](#explanation-of-a-result) |

[RULES.md](RULES.md) describes the rule file and the topology file.

The absence of an event is confirmed only if its time limit ends at or before the
time given by `--as-of`. The default is the time of the latest event. Rules that wait
for the end of a time limit are listed as pending.

If `--as-of` is omitted and the latest event is more than five minutes in the future, the
command prints an error. An event with an incorrect date would otherwise end all time
limits and confirm the absence of events that can still occur.

Control characters in ids and other texts are printed in an escaped form, such as `\n`, so
that an event cannot change the display of the result.

## Rule files

If `--rules` is a directory, all files with the extension `.yaml` or `.yml` in the
directory and its subdirectories are read as one set of rules:

```sh
chainette run --rules rules --topology topology.yaml events.jsonl
```

- Files and directories with a name that starts with `.` are skipped, as are files with
  other extensions.
- Symbolic links are followed.
- A YAML file that is not a rule file, such as a topology file, is reported as an error.

[RULES.md](RULES.md#several-files) describes how the files are combined.

If `--topology` is a directory, its files are selected in the same way and form one topology.
The rules and the topology require different directories.

## Events

The event file contains one JSON object per line. `-` reads the standard input,
which is the default for `run`.

```json
{"id": "p1", "at": "2026-01-05T10:00:00Z", "kind": "paid", "entity": "shop-a", "values": {"order_id": "A1"}}
```

| Key | Required | Description |
|---|---|---|
| `id` | yes | unique identifier |
| `at` | yes | date and time with an offset, as defined by RFC 3339 |
| `kind` | yes | type of the event |
| `entity` | yes | entity where the event occurred |
| `tags` | no | list of additional labels |
| `values` | no | texts or numbers by name |
| `source` | no | identifier of the original record |

Unknown keys are reported as errors. The order of the lines has no effect on the
result.

In the library, `EventFile` reads the same format with the feature `json`.

### Invalid events

A line is invalid if it cannot be read, if the `id`, the `kind` or the `entity` is empty,
or if another line contains a different event with the same `id`. Identical copies of an
event are valid and counted once.

By default, invalid lines stop the command without a result. Lines that cannot be read are
reported first. The other errors are reported after all lines can be read:

```text
events.jsonl:4: event `u7` has an empty entity
events.jsonl:9: different events have the id `u8`
events.jsonl:12: different events have the id `u8`
```

At most 100 errors are printed, followed by the number of further errors.

With `--skip-invalid`, the command excludes the invalid lines, prints them to the standard
error and evaluates the other events. The exit status is 0.

- All events with the same `id` and different content are excluded, because a choice
  between them would depend on the order of the lines.
- An excluded event can be the one that a rule requires to be absent. In this case, the
  rule confirms the absence although the event was part of the input.
- The time of an excluded event is part of the default of `--as-of` if the line can be read.

## check

`check` validates the rules, the topology and the settings. Errors include the file and the line.
Without `--topology`, link kinds and group kinds are not verified.

The output lists each rule file with its number of rules, its [metadata](RULES.md#meta), its
[disabled rules](RULES.md#enabled-and-valid) and its [settings](RULES.md#settings):

```text
rules/context.yaml: 0 rules
  name: Normal events
  description: Kinds of events that do not require an explanation
  owner: production
rules/vibration.yaml: 1 rule
  name: Vibration
  description: Machines that vibrate more than the other machines of their line
  owner: maintenance
  setting: vibration_ratio = 2, 1.5 by default
rules: 1 rule in 2 files
```

## run

`run` prints the [skipped rules](RULES.md#skipped-rules), the [warnings](RULES.md#warnings), the
incidents with the [impact](RULES.md#impact) of their causes, the findings, the
[provisional results](RULES.md#provisional), the pending rules, the
[excluded results](RULES.md#exceptions), the unexplained events, the ignored values, the
[disabled rules](RULES.md#enabled-and-valid) and the applied values of the [settings](RULES.md#settings). `--json` prints an object with the following keys:

| Key | Content |
|---|---|
| `as_of` | time up to which the events are complete |
| `settings` | applied values of the settings by name. A time is a text such as `5m` |
| `incidents` | list of incidents, sorted by time, or by weight if the rules contain [`weights`](RULES.md#weights) |
| `incidents[].causes` | possible causes by rank, with `id`, `kind`, `entity`, `at`, the explained `events` and their `weight`. `at` is `null` for a cause without an event |
| `incidents[].tied` | number of causes with the highest rank |
| `incidents[].events` | ids of the explained input events. The events from which a cause was created are not included |
| `incidents[].links` | links with `cause`, `effect`, `rule` and `version` |
| `incidents[].prefer_largest` | `value` and `causes` if [`prefer_largest`](RULES.md#prefer_largest) decided between equal causes. `value` is the name of the value, and `causes` contains the number of each equal cause by its id. Otherwise `null` |
| `incidents[].weight` | weight of the selected cause, or `null` without `weights`. This also applies to `weight` of a cause |
| `impacts` | impact of a failure for the entity of each selected cause, sorted by `entity`, with `lost`, `dependent` and `rerouted`. The list is empty if the topology does not define an impact |
| `created` | events created with `emit`, with `rule`, `version`, `event`, `decided_at`, `from` and `used` |
| `created[].decided_at` | time at which all conditions of the rule were satisfied. It is later than the time of the event if the rule contains `at` |
| `created[].from` | ids of the matched events for each entry of the rule |
| `created[].count` | number of all matched events for each entry with [`max_listed_events`](RULES.md#max_listed_events), of which `from` lists the first. The key is omitted without such an entry. This also applies to `provisional`, `pending` and `excluded` |
| `created[].used` | `true` if another rule uses the event, also for an excluded result |
| `provisional` | results that a later event can change, sorted by the time of the decision, with `rule`, `version`, `event`, `until` and `from` |
| `pending` | rules that are not decided yet, sorted by time, with `rule`, `version`, `until` and `from` |
| `pending[].until` | time at which the rule is decided |
| `excluded` | results excluded by `exceptions`, with `rule`, `version`, `reason`, `entity`, `at` and `events` |
| `excluded[].at` | time of the event that provides the entity, or `null` for a cause without an event |
| `unexplained` | ids of the unexplained events |
| `ignored` | values excluded by `above`, with `field`, `value` and `events` |
| `skipped` | rules without a result, with `rule`, `version`, `max_comparisons`, `required_comparisons` and `skipped_rules` |
| `skipped[].max_comparisons` | exceeded limit, or `null` if the rule depends on a skipped rule |
| `skipped[].required_comparisons` | minimum for the number of comparisons that the rule requires, or `null` if the rule depends on a skipped rule |
| `skipped[].skipped_rules` | ids of the skipped rules that create events for the rule |
| `disabled` | rules with `enabled: false`, with `rule` and `version`, sorted by `rule` |
| `invalid_events` | events excluded by `--skip-invalid`, with `id` and `error`. `id` is `null` if it is empty. Lines that cannot be read are only printed to the standard error |
| `warnings` | possible errors, with `rule`, `version`, `entry`, `kind`, `events`, `first_event` and `warning` |
| `warnings[].entry` | name of the entry, or `null` if the warning refers to a relation between entries, to `keep` or to several rules |
| `warnings[].kind` | `unknown_entity`, `text_value`, `missing_field`, `mixed_types` or `multiple_matches` |
| `warnings[].rules` | for `multiple_matches`, all rules that match the event, of which `rule` is the first. Otherwise `null` |
| `warnings[].events` | number of affected events |
| `warnings[].warning` | warning as text |

In the library, the feature `serde` provides the same output. `Report::with_impacts` adds
the list `impacts`.

[Result](RULES.md#result) describes the meaning of these parts. Skipped rules change the exit
status only with `--fail-on-skipped-rules`, and warnings do not change it. The text output
starts with the skipped rules and the warnings. It omits created events that another rule uses
and the values of created events, and prints at most 10 entities for each part of an impact.

### HTML report

`--html <file>` writes the same result to one HTML file, in addition to the output of
`run`:

```bash
chainette run --rules rules.yaml --topology topology.yaml --html report.html events.jsonl
```

The file contains no scripts and loads no other files. It can be opened in a browser
without a server and without network access. An existing file is replaced, unless it is
an input file. The file cannot be inside a directory given with `--rules` or
`--topology`.

For each incident, the report contains:

- the events in the order of time, with a line from each cause to the events that it
  explains
- the links between the entities, with the entities that a failure of the cause affects
- a table of the explained events, with the rule and the cause of each event
- the possible causes with a lower rank

The drawings contain the first 24 lines of the order of time and at most 36 entities.
Entities with the same links and the same state are drawn as one box. The first 50 incidents
have drawings, and each table contains at most 500 rows. The report states the number of
omitted parts. The output of `--json` is complete.

## test

`test` compares the result with an expected result. The expected result is a YAML or
JSON file with the keys of `run --json`:

```yaml
as_of: 2026-01-05T19:00:00Z
incidents:
  - causes:
      - { id: f1, events: [u1, u2] }
    events: [u1, u2]
unexplained: [p3]
```

- Only the given keys are compared. A file without `created` accepts any created
  events, and `created: []` requires that no event is created.
- A file without `skipped` requires that no rule is skipped.
- Lists are compared completely and in order. `created` lists the events of a rule by
  time. A rule precedes the rules that use its events. Otherwise, the rules are sorted
  by id.
- Created events and pending rules have the following form:

  ```yaml
  created:
    - rule: paid-twice
      event: { kind: double_charge, entity: shop-b, values: { order_id: A4 } }
      from: { p: [p4, p5] }
  pending:
    - { rule: paid-not-shipped, until: 2026-01-09T09:00:00Z, from: { paid: [p6] } }
  ```

- The id of a created event contains the events that identify it, such as
  `paid-twice#p4`. A cause without an event has an id such as `device_down@switch-1#u3`.
  See [ids of results](RULES.md#ids-of-results).
- `as_of` is used for the evaluation, unless `--as-of` is given.

Each difference is printed on a separate line:

```text
expected.yaml: failed
  incidents[0].causes[1].id: expected "equipment_fault@ap-1#u2", found "equipment_fault@switch-c#u1"
```

The output of `run --json` can be used as the expected result after the result has
been verified.

## explain

`explain` evaluates whether one match of a rule contains all given events. The
conditions are evaluated one after another. The first condition that no combination
of events satisfies is reported as failed.

```sh
chainette explain --rules rules.yaml --topology topology.yaml events.jsonl f1 u3
```

```text
rule fault-cuts-off does not match
  satisfied      `fault` selects events with kind `equipment_fault`: f1
  satisfied      `lost` selects events with kind `unreachable`: u3
  satisfied      `lost` occurs between -1m and 10m after `fault`: 2m
  failed         a failure of `fault` cuts off `lost` over links `connected`: `switch-b` does not cut off `switch-d`
  note: `--silent <entity>` evaluates a cause without an event
```

- Without `--rule`, all rules that select the given events are explained.
- Without an id, `explain` evaluates whether a rule matches any events.
- `--silent switch-c` evaluates whether a failure of `switch-c` without an event
  explains the given events.
- The ids of created events, such as `line-down#p1`, are accepted. They select the rules that
  use the created event.
- For an entry without a given event, a satisfied condition lists the events of one combination
  that satisfies the conditions. Counts and sums include all events of this combination.
- [Skipped rules](RULES.md#skipped-rules) have no explanation and are listed as skipped.
- [Disabled rules](RULES.md#enabled-and-valid) have no explanation and are listed as disabled if
  `--rule` and `--result` are not given. `--rule` with a disabled rule is an error.

A rule that matches does not always determine the cause of an incident. If several
causes explain the same event, `run` lists all of them by rank.

### Explanation of a result

`--result <id>` explains one entry of `created` or `provisional` with the events of this
result:

```sh
chainette explain --rules rules.yaml --result 'repeated-failure#4' events.jsonl
```

```text
rule repeated-failure matches
  satisfied      `last` selects events with kind `job_failed`: 4
  satisfied      `earlier` selects events with kind `job_failed`: 1, 2, 3
  satisfied      `last` occurs between 1s and 10m after `earlier`: 2m to 6m
  satisfied      `earlier`, `last` have the same entity: `job-a`
  satisfied      `earlier` has at least 2 events: 3 events
```

- An event can be part of several results. The id of the result selects the events of this
  result, while the id of an event selects any match that contains the event.
- A [provisional result](RULES.md#provisional) is explained as if no further events occur. The
  output contains the time of the decision.
- The option cannot be combined with ids of events, `--rule` or `--silent`. An id without a
  result is an error. [Excluded results](RULES.md#exceptions) have no id.

### Values of the conditions

`--json` prints an object with the following keys:

| Key | Content |
|---|---|
| `as_of` | time up to which the events are complete |
| `explanations` | list of explained rules |
| `explanations[].rule` | id of the rule, followed by its `version` |
| `explanations[].result` | id given by `--result`, or `null` |
| `explanations[].until` | time of the decision for a provisional result, or `null` |
| `explanations[].matches` | `true` if all conditions are satisfied |
| `explanations[].from` | ids of the matched events for each entry of the rule, empty if the rule does not match |
| `explanations[].count` | number of all matched events for each entry with [`max_listed_events`](RULES.md#max_listed_events). The key is omitted without such an entry |
| `explanations[].conditions` | conditions in the order of evaluation, with `type`, `entries`, `state`, `expected`, `found` and `text` |
| `skipped` | skipped rules, as in the output of `run` |
| `disabled` | disabled rules, as in the output of `run`. The list is empty with `--rule` or `--result` |

```json
{
  "type": "count",
  "entries": ["earlier"],
  "state": "satisfied",
  "expected": { "gte": 2 },
  "found": { "count": 3 },
  "text": "`earlier` has at least 2 events: 3 events"
}
```

`state` is `satisfied`, `failed` or `not_evaluated`. The text can change between versions.

#### Conditions

`expected` contains the values of the rule, and `found` contains the values of the events. A
key is omitted if the value does not exist. Durations are numbers of milliseconds.

| `type` | Condition | `expected` | `found` |
|---|---|---|---|
| `events` | an entry selects events | `kinds`, `tags`, `values` | `events`, and `count` if `max_listed_events` shortens the list |
| `silent` | the entity of `--silent` is not an origin | `entity` | |
| `time` | time limit | `min_ms`, `max_ms` | `min_ms`, `max_ms` |
| `same` | relation `same` | `field` | `common`, or `values` and `ignored` if failed |
| `different` | relation `different` | `field` | `values` |
| `shared` | relation `shared` | `field` | `values`, and `ignored` if failed |
| `linked` | relation `linked` | `link`, `hops` | `from` and `to`, or `missing` if failed |
| `cut_off` | relation `cut_off` | `link` | `from` and `to`, or `missing` if failed |
| `value` | relation `value` | `value`, `of`, and `gt`, `gte`, `lt` or `lte` with the second `value` and `of`. `tolerance` or `tolerance_percent` if given | `values` |
| `function` | relation `function` | `name` | `rejected` if failed |
| `count` | number of events or of distinct values | `gte`, `distinct`, `within_ms` | `count`, `values` |
| `sum` | minimum of a sum | `value`, `gte`, `within_ms` | `sum` |
| `sum` | relation `sum` | `value`, `of`, and `gt`, `gte`, `lt` or `lte` with the second `value` and `of`. `tolerance` or `tolerance_percent` if given | `sum`, and `values` of the other event, or `until` if failed before the sum is decided |
| `min_percent` | percentage of the related entities, given as `min_percent` of a relation | `gte`, and the values of the relation | `count`, `total` |
| `absent` | entry with `count: 0` | `kinds`, `tags`, `values` | `events` or `until` if failed |
| `first_match` | no previous rule has a result | | `rule` and `result`, or `until` if failed |
| `once` | no other match of the rule contains the event of an entry with `once` | | `events` of the other match, and its `result`, if failed |
| `unexplained` | no event at the entity of `--silent` explains the given events | `entity` | `events` if failed |
| `valid` | the event in `entity` or `cause` is within the period of the rule, listed only for a rule with `valid` | `from`, `until` | `values` |
| `exceptions` | no exception applies | | `reason` if failed |
| `given` | the entries select all given events, listed only if failed | | `not_selected` |
| `source` | the entries match events with different sources, listed only if failed | | |

- `field` and `distinct` are `entity`, `kind` or `tag`, or an object such as
  `{ "group": "line" }` or `{ "value": "job" }`.
- In `found`, `values`, `ignored` and `not_selected` are objects with the id of each event.
  `ignored` contains the values excluded by [`ignore`](RULES.md#ignore).
- `values` of `count` lists the distinct values, and `values` of `valid` contains the times.
- `missing` lists for each entity at `from` the entities at `to` without a path, or the
  entities that a failure does not cut off.
- `count` and `sum` of a failed minimum are the largest numbers that a combination reaches. `sum`
  of a failed relation belongs to the first combination that satisfies the other conditions.
- `count` of `min_percent` is the number of entities with an event, and `total` is the number of
  all related entities.
- `until` is the time at which the condition can be confirmed if no further events occur.
- `once` has no `result` if the other match is a cause or if an exception excludes its result.
- `first_match` has no `result` if an exception excludes the result of the previous rule.
- `not_selected` contains the `kind` of the event. If only a comparison with
  [`peers`](RULES.md#value) excludes the event, it contains the name of the `value`, with
  `found`, `median` and `members`, or with `until`.

In the library, `Condition::expected_values` and `Condition::found_values` return the same
values. The feature `serde` provides the same output for each explanation.

## diff

`diff` prints the differences between the reports of two evaluations. An application that
evaluates the events periodically can determine which results are new, changed or no longer
valid:

```sh
chainette run --rules rules.yaml --json events.jsonl > current.json
chainette diff previous.json current.json
```

```text
results: 0 added, 1 changed, 120 unchanged, 1 removed
  changed: failure#e4 -> failure#late, parts: id, at, events, decided_at
  removed: failure#e9, the events no longer satisfy the rule
incidents: 0 added, 0 changed, 0 unchanged, 0 removed
```

The files are outputs of `run --json`. A list that is missing in the output of an earlier version
is empty. If `as_of` of the previous report is later than `as_of` of the current report, the
command prints an error. The rules are not required.

`--json` prints an object with the differences of the created and provisional events in `results`
and of the incidents in `incidents`. The id of an incident is the id of its first cause. Both
objects have the same keys:

| Key | Content |
|---|---|
| `added` | ids of the current results without a previous result |
| `changed` | continued results with a difference |
| `changed[].previous` | id in the previous report |
| `changed[].current` | id in the current report |
| `changed[].parts` | names of the [changed parts](#changed-parts) |
| `unchanged` | ids of the continued results without a difference |
| `removed` | previous results that are not continued |
| `removed[].id` | id in the previous report |
| `removed[].type` | [type of the removal](#removed-results) |
| `removed[].events` | ids of the missing events for `missing_events`, otherwise empty |
| `removed[].reason` | reason of the exception for `excluded`, otherwise `null` |

In the library, `Diff::new` returns the same differences. The feature `serde` implements
`Serialize` for `Diff`, and `Deserialize` for `ReportFile`, which reads the output of `run --json`.

### Continued results

The id of a result contains the ids of events. It changes if an earlier event arrives late. A
result therefore continues a previous result of the same rule under one of these conditions, in
this order:

1. Both have the same id.
2. Both have common input events. For a created event, the events from which it was created are
   used. The results with the most common events are connected first, and then the earliest
   results.
3. Both have the same entity, and a result of the current report contains input events of both.
   The results with the fewest events are evaluated first.

A result continues at most one previous result, and at most one result continues it. If the events
of a result are divided between several results, one of them continues it and the others are listed
in `added`. If several results are combined, one of them is continued and the others are listed in
`removed`.

An incident continues the previous incident with the most common events. The events of its causes
with the highest rank are included.

Results of different rules are not connected. If another rule of a
[`first_match`](RULES.md#first_match) list applies, the previous result is listed in `removed`
and the new result in `added`.

### Changed parts

| Part | Difference |
|---|---|
| `id` | the id |
| `version` | version of the rule |
| `kind`, `entity`, `at`, `values` | the created event |
| `events` | matched events of a result or their number, or explained events of an incident |
| `decided` | a provisional result has been decided, or a decided result is provisional |
| `decided_at`, `until` | time of the decision |
| `used` | another rule uses the created event, or no longer uses it |
| `causes`, `tied`, `links` | causes and links of an incident |

[Impacts](RULES.md#impact) and warnings are not compared.

### Removed results

| Type | Meaning |
|---|---|
| `not_matched` | the events no longer satisfy the rule, or they are part of a result that continues another result |
| `missing_events` | the current report does not contain all input events of the result |
| `excluded` | an [exception](RULES.md#exceptions) applies |
| `skipped` | the rule was [skipped](RULES.md#skipped-rules) in the current evaluation |
| `disabled` | the rule is [disabled](RULES.md#enabled-and-valid) in the current evaluation |

If several types apply, the first one in the order `disabled`, `skipped`, `excluded`,
`missing_events` is listed. An incident has the type `disabled` or `skipped` if this applies to
one of its rules.

Only `not_matched` indicates that the result is no longer valid. A result with `missing_events`
can still be valid if the application passes only the events of the last hours.

An event with a kind in [`context`](RULES.md#context) is listed as missing if no result of the
current report contains it, because a report does not list it as unexplained.
The same applies to an event that a result contains but does not list because of
[`max_listed_events`](RULES.md#max_listed_events).

### Changed rules

`diff` also shows the effect of a changed rule. Both versions of the rules are applied to the same
events with the same `--as-of`:

```sh
chainette run --rules rules --as-of 2026-01-05T12:00:00Z --json events.jsonl > previous.json
chainette run --rules changed --as-of 2026-01-05T12:00:00Z --json events.jsonl > current.json
chainette diff previous.json current.json
```

The effect of another value of a [setting](RULES.md#settings) can be determined with `--settings`
in the second command. The settings of the two reports are not compared.

## impact

`impact` prints the entities that a failure of each given entity affects. The command requires
only the topology, for example to plan the maintenance of a device:

```sh
chainette impact --topology topology.yaml switch-b ap-1
```

```text
switch-b: 2 lost (ap-1, switch-c), 1 dependent (door-reader), 1 rerouted (switch-d)
ap-1: 1 dependent (door-reader)
```

- [RULES.md](RULES.md#impact) describes the parts of the impact. They are identical to the result
  of `Topology::impact_of` and to the impact in the output of `run`.
- The text output lists all affected entities, in contrast to `run`.
- The impact is determined for each entity separately. A simultaneous failure of several
  entities is not supported.
- An entity that the topology does not contain is an error.
- A topology without `dependent` and without a path from an origin is an error, because it
  does not define an impact.

With `--json`, the output contains the list `impacts` with an object for each given entity, in the
order of the command line. The objects have the same keys as in the output of `run`:

```json
{
  "impacts": [
    {
      "entity": "ap-1",
      "lost": [],
      "dependent": ["door-reader"],
      "rerouted": []
    }
  ]
}
```

## Exit status

| Status | Meaning |
|---|---|
| 0 | completed |
| 1 | error in a file or in the input |
| 2 | invalid command line |
| 3 | `test` found a difference |
| 4 | `run` or `explain` skipped a rule, with `--fail-on-skipped-rules` |

`test` compares the [skipped rules](RULES.md#skipped-rules) with the expected result. If the
expected result contains no skipped rules, a skipped rule is a difference.
