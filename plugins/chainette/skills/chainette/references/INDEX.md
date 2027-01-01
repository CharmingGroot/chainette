# Index of operations

This index lists every operation of the rule files, the topology files and the command. Each line
links to the section with the details, so that only the required sections of
[RULES.md](RULES.md) and [CLI.md](CLI.md) have to be read.

- **Form** shows an example. `a` and `b` are the names of entries in `events`.
- **Decided** is the time from which later events no longer change whether the condition is
  satisfied.
- **Since** is the first version that supports the operation. The
  [changelog](https://github.com/CharmingGroot/chainette/blob/main/CHANGELOG.md) lists the changes
  of each version.

## Selection by statement

| Statement | Operation |
|---|---|
| A causes B | `cause` |
| A occurs without B | `count: 0` |
| N events occur within a time | `count` with `span` |
| a total reaches a limit | `sum` in an entry |
| a number differs from the number of another event | `value` in `relate` |
| a total differs from the number of another event | `sum` in `relate` |
| a number differs from similar entities | `peers` |
| events occur at most entities of a group | `min_percent` |
| a failure separates entities from the network | `cut_off` |
| the cause may not send an event | `silent` |
| only the first of several rules applies | `first_match` |

## Entries

Keys of an entry in `events`.

| Form | Meaning | Decided | Since | Details |
|---|---|---|---|---|
| `kind: disk_full` | events of one kind | with the event | 0.1 | [events](RULES.md#events-1) |
| `kinds: [disk_full, disk_slow]` | events of several kinds | with the event | 0.1 | [events](RULES.md#events-1) |
| `tag: alarm` | events with a tag | with the event | 0.1 | [events](RULES.md#events-1) |
| `tags: [alarm, urgent]` | events with at least one of the tags | with the event | 0.1 | [events](RULES.md#events-1) |
| `value: { celsius: { gte: 80, lt: 120 } }` | limits for a number | with the event | 0.1 | [value](RULES.md#value) |
| `value: { mm_per_s: { peers: { group: line, ratio: { gte: 2 }, count: { gte: 3 }, within: 1m } } }` | comparison with the median of the other members of a group | after `within` | 0.2 | [value](RULES.md#value) |
| `count: { gte: 3 }` | minimum number of events | when the number is reached | 0.1 | [count](RULES.md#count-and-span) |
| `count: { gte: 3, distinct: entity }` | minimum number of different entities, kinds, tags, groups or values | when the number is reached | 0.1 | [count](RULES.md#count-and-span) |
| `count: 0` | no event | after the time limit | 0.1 | [count](RULES.md#count-and-span) |
| `sum: { amount: { gte: 1000 } }` | minimum sum of a number | when the sum is reached | 0.1 | [sum](RULES.md#sum) |
| `count: { gte: 3 }, span: 15m` | maximum time between the first and the last counted event | when the number is reached | 0.1 | [span](RULES.md#count-and-span) |
| `silent: allowed` | also entities without the event, for a cause | with the explained events | 0.1 | [silent](RULES.md#silent) |
| `once: true` | each event in at most one match | with the match | 0.5 | [once](RULES.md#once) |
| `count: { gte: 3 }, max_listed_events: 10` | number of events that a result lists | no condition | 0.8 | [max_listed_events](RULES.md#max_listed_events) |

## Relations

Items of `relate`.

| Form | Meaning | Decided | Since | Details |
|---|---|---|---|---|
| `{ same: order_id, of: [a, b] }` | one common value. Also `entity`, `kind`, `tag` and `{ group: line }` | with the events | 0.1 | [relate](RULES.md#relate) |
| `{ same: order_id, of: [a] }` | separate evaluation of a count for each value | with the events | 0.1 | [relate](RULES.md#relate) |
| `{ different: entity, of: [a, b] }` | no common value | with the events | 0.3 | [different](RULES.md#different) |
| `{ shared: { group: line }, of: [a, b] }` | at least one common value for each two events | with the events | 0.5 | [shared](RULES.md#shared) |
| `{ linked: uses, from: a, to: b }` | a link between the entities | with the events | 0.1 | [relate](RULES.md#relate) |
| `{ linked: uses, from: a, to: b, hops: 3 }` | a path with a maximum number of links | with the events | 0.1 | [relate](RULES.md#relate) |
| `{ cut_off: connected, from: a, to: b }` | no path from an origin if the entity of `a` fails | with the events | 0.1 | [relate](RULES.md#relate) |
| `{ linked: uses, from: a, to: b, min_percent: 50 }` | minimum percentage of the linked entities or of the members of a group | when the percentage is reached | 0.7 | [min_percent](RULES.md#min_percent) |
| `{ value: amount, of: a, gt: { value: amount, of: b } }` | comparison of the numbers of two events with `gt`, `gte`, `lt` or `lte` | with the events | 0.6 | [value of two events](RULES.md#value-of-two-events) |
| `{ sum: amount, of: a, lt: { value: amount, of: b } }` | comparison of the sum of several events with the number of another event | after the time limit | 0.9 | [sum of several events](RULES.md#sum-of-several-events) |
| `{ value: amount, of: a, gt: { value: amount, of: b }, tolerance: 1 }` | accepted difference of `value` or `sum` with `gt` or `lt`, in the unit of the values | as the relation without it | 0.9 | [tolerance](RULES.md#tolerance) |
| `{ value: amount, of: a, gt: { value: amount, of: b }, tolerance_percent: 2 }` | accepted difference as a percentage of the second number | as the relation without it | 0.9 | [tolerance](RULES.md#tolerance) |
| `{ function: exceeds_order, of: [a, b] }` | condition in Rust, only with the library | with the events | 0.2 | [function](RULES.md#function) |

## Time limits

Items of `time`.

| Form | Meaning | Since | Details |
|---|---|---|---|
| `{ from: a, to: b, max: 10m }` | `b` occurs at most 10 minutes after `a` | 0.1 | [time](RULES.md#time) |
| `{ from: a, to: b, min: -1m, max: 10m }` | minimum time. A negative time accepts the reverse order | 0.1 | [time](RULES.md#time) |

## Results

Exactly one of `cause` and `emit` in each rule.

| Form | Meaning | Since | Details |
|---|---|---|---|
| `cause: a` | `a` causes the other events | 0.1 | [cause](RULES.md#cause-and-emit) |
| `cause: a, prefer_largest: days_late` | selection between equal causes by a number | 0.7 | [prefer_largest](RULES.md#prefer_largest) |
| `emit: { kind: late, entity: a }` | creates an event that other rules can use | 0.1 | [emit](RULES.md#cause-and-emit) |
| `emit: { kind: late, entity: a, keep: [order_id] }` | copies values to the created event | 0.1 | [emit](RULES.md#cause-and-emit) |
| `emit: { kind: late, entity: a, at: a }` | time of the created event | 0.3 | [emit](RULES.md#cause-and-emit) |

## Rules

Keys of a rule, in addition to the result.

| Form | Meaning | Since | Details |
|---|---|---|---|
| `id: late-order` | unique identifier | 0.1 | [rules](RULES.md#rules) |
| `events: [...]` | the [entries](#entries) | 0.1 | [rules](RULES.md#rules) |
| `relate: [...]` | the [relations](#relations) between the entries | 0.1 | [relate](RULES.md#relate) |
| `time: [...]` | the [time limits](#time-limits) between the entries | 0.1 | [time](RULES.md#time) |
| `version: 2` | version of the rule, included in each result | 0.1 | [rules](RULES.md#rules) |
| `provisional: true` | lists a result before it is decided | 0.5 | [provisional](RULES.md#provisional) |
| `enabled: false` | disables the rule | 0.5 | [enabled](RULES.md#enabled-and-valid) |
| `valid: { from: 2026-01-01T00:00:00Z, until: 2026-03-01T00:00:00Z }` | period of the events | 0.5 | [valid](RULES.md#enabled-and-valid) |

## Rule files

Keys of a rule file. `first_match` and `unique_match` are items of `rules`.

| Form | Meaning | Since | Details |
|---|---|---|---|
| `rules: [...]` | list of rules | 0.1 | [rules](RULES.md#rules) |
| `first_match: [...]` | only the first matching rule of a list has a result | 0.5 | [first_match](RULES.md#first_match) |
| `unique_match: [...]` | warning if several rules of a list match the same event | 0.5 | [unique_match](RULES.md#unique_match) |
| `context: [backup_start]` | kinds that require no explanation | 0.1 | [context](RULES.md#context) |
| `ignore: [{ same: customer, values: [guest] }]` | values that do not relate events | 0.1 | [ignore](RULES.md#ignore) |
| `ignore: [{ same: customer, above: 500 }]` | frequent values that do not relate events | 0.1 | [ignore](RULES.md#ignore) |
| `exceptions: [{ entities: [test-1], reason: test machine }]` | excludes results by `rules`, `entities`, `values` or `valid` | 0.5 | [exceptions](RULES.md#exceptions) |
| `weights: [{ kind: line_stopped, weight: 5 }]` | how much an event counts for the selection of a cause | 0.7 | [weights](RULES.md#weights) |
| `settings: { limit: 5m }` | named limits, used as `$limit` | 0.5 | [settings](RULES.md#settings) |
| `meta: { type: rules, name: Disk load, description: Slow disks, owner: infrastructure }` | description of the file | 0.3 | [meta](RULES.md#meta) |

## Topology files

| Form | Meaning | Since | Details |
|---|---|---|---|
| `links: [[web, uses, db]]` | links between entities | 0.1 | [topology](RULES.md#topology) |
| `undirected: [connected]` | link kinds that apply in both directions | 0.1 | [topology](RULES.md#topology) |
| `origins: [core]` | entities from which reachability is evaluated | 0.1 | [topology](RULES.md#topology) |
| `groups: { line: { line-1: [press-1, press-2] } }` | groups of entities | 0.1 | [topology](RULES.md#topology) |
| `dependent: { uses: from }` | dependent entity of a link, `from` or `to`, for the impact of a failure | 0.3 | [impact](RULES.md#impact) |

## Commands

| Command | Meaning | Since | Details |
|---|---|---|---|
| `check` | validates rules, topology and settings | 0.1 | [check](CLI.md#check) |
| `run` | applies the rules to events | 0.1 | [run](CLI.md#run) |
| `test` | compares the result with an expected result | 0.1 | [test](CLI.md#test) |
| `explain` | shows the conditions of a rule for given events, or of one result | 0.1 | [explain](CLI.md#explain) |
| `diff` | shows the differences between two results | 0.5 | [diff](CLI.md#diff) |
| `impact` | shows the entities that a failure affects | 0.6 | [impact](CLI.md#impact) |

| Option | Meaning | Since |
|---|---|---|
| `--rules` | rule file or directory | 0.1 |
| `--topology` | topology file or directory | 0.1 |
| `--settings` | file with other values of the settings | 0.5 |
| `--as-of` | time up to which the events are complete | 0.1 |
| `--max-comparisons` | limit for the comparisons of a rule | 0.3 |
| `--threads` | number of threads that evaluate the rules | 0.10 |
| `--skip-invalid` | excludes invalid events | 0.4 |
| `--fail-on-skipped-rules` | exit status 4 if a rule is skipped | 0.5 |
| `--json` | output as JSON | 0.1 |
| `--html` | output as an HTML file | 0.3 |
| `--rule` | explains one rule | 0.1 |
| `--silent` | evaluates an entity as a cause without an event | 0.1 |
| `--result` | explains one result | 0.5 |
| `--version` | version of the command | 0.1 |
| `--help` | description of the commands and options | 0.1 |

## Output for programs

| Output | Details |
|---|---|
| keys of `run --json` | [run](CLI.md#run) |
| keys of `explain --json` | [values of the conditions](CLI.md#values-of-the-conditions) |
| exit status | [exit status](CLI.md#exit-status) |
| HTTP service | [SERVER.md](https://github.com/CharmingGroot/chainette/blob/main/docs/SERVER.md) |
| library | [docs.rs](https://docs.rs/chainette) |
