# Rule and topology files

A topology file defines entities, their links and their groups. A rule file
defines how events are correlated. Both files are YAML. Unknown keys, undefined
names and duplicate keys are reported as errors.

[INDEX.md](INDEX.md) lists all operations with an example, the first version and a link to the
section with the details.

## Events

Events are classified before they are passed to chainette. An event has the
following fields:

| Field | Description | Example |
|---|---|---|
| kind | type of the event | `disk_peak` |
| entity | entity where the event occurred | `db-01` |
| time | time of occurrence, `at` in an event file | `2026-01-05T10:00:00Z` |
| tags | additional labels, optional | `alarm` |
| values | named texts or numbers, optional | `order_id: B7`, `celsius: 81` |
| source | identifier of the original record, optional | `line-1093` |

A record classified into several kinds produces several events with the same
source. These events are counted once by `count` and cannot match two entries of
the same rule.

## Topology

```yaml
undirected: [connected]
dependent: { uses: from }
origins: [noc]
links:
  - [web-01, uses, db-01]
  - [app-02, uses, db-01]
  - [switch-1, connected, noc]
  - [db-01, connected, switch-1]
  - [pump-1, supplies, press-1]
groups:
  site:
    north: [db-01, web-01]
  line:
    line-1: [press-1, press-2]
```

| Key | Description |
|---|---|
| `links` | list of `[from, kind, to]`, for example `[web-01, uses, db-01]` if `web-01` uses `db-01` |
| `undirected` | link kinds that apply in both directions |
| `dependent` | link kinds that define a dependence, and the dependent entity of the link, `from` or `to` |
| `origins` | entities from which reachability is evaluated for `cut_off` and the impact |
| `groups` | group kind, group name and members |

Link kinds and group kinds are defined by the user. A relation in a rule follows
links of one kind. A path over several link kinds has to be added to the file as
a separate link kind.

Entities do not have to be defined in the topology. An entity without links or
groups does not match `linked`, `cut_off` or a group relation.

The topology can also be [divided into several files](#several-files).

## Rules

```yaml
rules:
  - id: disk-peak-with-slow-users
    events:
      - { as: peak, kind: disk_peak }
      - { as: slow, kind: slow_response, count: { gte: 1 } }
    relate:
      - { linked: uses, from: slow, to: peak }
    time:
      - { from: peak, to: slow, max: 10m }
    emit: { kind: overloaded_disk, entity: peak }
```

This rule creates an `overloaded_disk` event if slow responses occur within 10
minutes after a disk peak, at entities that use the entity with the disk peak.
With `cause: peak` instead of `emit`, the rule defines the disk peak as the cause
of the slow responses.

An event can match any number of rules. If only one of several rules must have a result
for an event, the rules are listed in [`first_match`](#first_match). If the rules are intended
to exclude each other, [`unique_match`](#unique_match) reports an overlap.

A limit that several rules have in common, or that differs between applications, can be
defined in [`settings`](#settings).

| Key | Required | Description |
|---|---|---|
| `id` | yes | unique identifier, included in each result |
| `version` | no | integer, included in each result (default: 1) |
| `provisional` | no | `true` lists a result before a later event can no longer prevent it, see [provisional](#provisional) |
| `enabled` | no | `false` disables the rule, see [enabled and valid](#enabled-and-valid) |
| `valid` | no | period of the events to which the rule applies, see [enabled and valid](#enabled-and-valid) |
| `events` | yes | events that the rule requires |
| `relate` | no | relations between the events, all of which must be satisfied |
| `time` | with two or more entries in `events` | time limits between the events, all of which must be satisfied |
| `cause` or `emit` | exactly one | result of the rule |

## events

| Key | Description |
|---|---|
| `as` | name of the entry within the rule, required |
| `kind`, `kinds` | one kind, or a list of accepted kinds |
| `tag`, `tags` | one tag, or a list of accepted tags |
| `value` | numeric limits, and the comparison with the other members of a group |
| `count`, `sum`, `span` | required number of events, required sum of a value, and the time in which they must be reached |
| `silent` | `allowed` includes entities without the event |
| `once` | `true` uses each event for at most one match of the rule |
| `max_listed_events` | number of events of an entry with `count` or `sum` that a result lists |

Each entry requires a kind or a tag. If both are given, an event must match
both.

### count and span

| Form | Matches |
|---|---|
| no `count` | a single event, with one evaluation of the rule per matching event |
| `count: { gte: 3 }` | all matching events, if there are at least 3 |
| `count: { gte: 3, distinct: entity }` | all matching events, if they occurred at 3 or more different entities |
| `count: 0` | the absence of a matching event |

`distinct` accepts the same names as `same` in `relate`. Events without the
value are excluded. If an entry lists `tags`, `distinct: tag` counts only the
listed tags.

`span` limits the time between the first and the last event of the count. The
limit is inclusive. `span` is required
if the rule has no other entry. Overlapping time spans that reach the minimum are
combined into one result. For example, five restarts at intervals of 5 minutes
produce one result for `count: { gte: 3 }` and `span: 15m`.

```yaml
rules:
  - id: many-hot-machines
    events:
      - as: hot
        kind: temperature
        value: { celsius: { gte: 80 } }
        count: { gte: 2, distinct: entity }
        span: 10m
    relate:
      - { same: { group: line }, of: [hot] }
    emit: { kind: line_hot, entity: hot }
```

### sum

`sum` maps the name of a value to the minimum sum of the matching events. The
following rule matches if the refunds of a customer reach 1000 within a day:

```yaml
rules:
  - id: large-refunds
    events:
      - { as: r, kind: refund, sum: { amount: { gte: 1000 } }, span: 1d }
    relate:
      - { same: customer, of: [r] }
    emit: { kind: refund_spike, entity: r, keep: [customer] }
```

- `sum` selects all matching events in the same way as `count`. If both are given,
  both minimums must be reached within `span`.
- Events without the value, and events with a text instead of a number, are
  excluded.
- Events with the same `source` and the same number are added once.
- Negative numbers reduce the sum. The minimum must be positive.
- Decimal numbers are added without visible rounding errors: 0.7 and 0.1 reach a
  minimum of 0.8.
- The relation [`sum`](#sum-of-several-events) compares a sum with a value of another event.

### value

`value` maps the name of a value to its limits: `gt`, `gte`, `lt` and `lte`.
Events without the value, and events with a text instead of a number, do not
match.

```yaml
rules:
  - id: cold-storage-warms-up
    events:
      - { as: t, kind: temperature, value: { celsius: { gt: -10, lt: 60 } } }
    emit: { kind: storage_warm, entity: t }
```

`peers` compares the value with the median of the other members of a group. The
following rule matches if a machine vibrates at least twice as much as the other
machines of its line:

```yaml
rules:
  - id: vibration-stands-out
    events:
      - as: v
        kind: vibration
        value:
          mm_per_s:
            gte: 2
            peers: { group: line, ratio: { gte: 2 }, count: { gte: 3 }, within: 1m }
    emit: { kind: vibration_outlier, entity: v }
```

| Key | Description |
|---|---|
| `group` | group kind in the topology |
| `ratio` | limits for the value divided by the median: `gt`, `gte`, `lt` and `lte`, each positive |
| `count` | minimum number of other members with a value |
| `within` | maximum time between the event and the values of the other members, before or after the event |

- All keys are required. The other limits of the value are optional.
- Each member is represented by its value closest in time to the event. If two
  values are equally close, the earlier one is used.
- Only events of the same kind are compared. If the entry lists tags, the events
  of the other members also require one of these tags.
- If the entity belongs to several groups of this kind, the members of all these
  groups are included.
- The comparison is decided when `within` has passed after the event, because a
  closer value can occur until then. An event created by the rule has this time or
  a later one.
- If the median is 0, a positive value exceeds every ratio. If the median is
  negative, the event does not match.

### silent

A failed entity may be unable to send an event. With `silent: allowed`, the rule
also evaluates entities without the event. The key is accepted only for the
cause of a rule. The entry requires exactly one `kind` and a `linked` or
`cut_off` relation to an entry other than `count: 0`. The relation determines the
entities to evaluate. Origins are excluded.

```yaml
rules:
  - id: silent-device-cuts-off
    events:
      - { as: device, kind: device_down, silent: allowed }
      - { as: lost, kind: unreachable, count: { gte: 1 } }
    relate:
      - { cut_off: connected, from: device, to: lost }
    time:
      - { from: device, to: lost, min: -1m, max: 10m }
    cause: device
```

- The time of the failure is unknown. The rule matches if at least one time
  satisfies all time limits. In the example, the `unreachable` events of one
  failure occur within 11 minutes.
- Later events of the same entity result in a separate cause.
- Several rules with the same kind refer to the same cause if a common time
  satisfies the time limits of all rules.
- If the entity sent the event, the event is used for all events that it explains.

### once

If several events match the same event of another entry, each combination has a result. With
`once: true`, each event of the entry is part of at most one match of the rule:

```yaml
rules:
  - id: job-run
    events:
      - { as: start, kind: job_started }
      - { as: end, kind: job_completed, once: true }
    relate: [{ same: job, of: [start, end] }]
    time: [{ from: start, to: end, max: 1h }]
    emit: { kind: job_run, entity: start }
```

For starts at 10:00 and 10:01 and a completion at 10:02, the rule has one result with the start
at 10:01. Without `once`, it also has a result with the start at 10:00.

- The match that is decided first has priority. If several matches are decided at the same time,
  the match with the shortest time between its events has priority, followed by the match with
  the earlier events. The additional events of an entry with `count` are not considered.
- A match that is decided later does not change an existing result.
- An event of an entry without `once` can be part of several matches. If each start and each
  completion belong together, both entries require the key.
- The key applies to one rule. Other rules can use the same event.
- An event of an [excluded result](#exceptions) is also used. In [`first_match`](#first_match),
  the next rule applies to an event if its match has no result because of `once`.
- Undecided matches with the same event are all listed as [pending](#pending-rules). Only the
  first of them is listed as a [provisional result](#provisional).
- An entry with `count` or `sum` does not accept the key, and neither does a rule with
  `silent: allowed`.

### max_listed_events

A result lists all events of an entry with `count`. If many events of one entity occur within the
time limits, each of the results contains almost the same long list. `max_listed_events` limits the
list to the earliest events, and the result contains the number of all events:

```yaml
rules:
  - id: repeated-jam
    events:
      - { as: first, kind: jam }
      - { as: more, kind: jam, count: { gte: 3 }, max_listed_events: 10 }
    relate: [{ same: entity, of: [first, more] }]
    time: [{ from: first, to: more, max: 10m }]
    emit: { kind: unstable_press, entity: first, at: first }
```

- All conditions apply to all events. The list contains the earliest of the events that satisfy the
  conditions, wherever they occur in the input.
- The key does not change which results a rule has, or their entity, time and values. Only the
  lists of events differ.
- The number of all events is in `count` of the [JSON output](CLI.md#run), and `explain` prints it.
- The events that are not listed remain part of the result. They are not unexplained, and a rule that
  uses the created event refers to all of them.
- The key requires `count` or `sum`, and `emit`.

With the key, the events with the same properties are compared once, and the following results
only determine which of them are within the time limits. The time, the memory and the number of
comparisons then grow approximately in proportion to the number of events. In the following cases,
the key limits only the lists, and each event is compared for each result:

- all entries of the rule have a `count` or a `sum`
- the entry contains `sum`, `distinct` or `span`
- `same` refers only to this entry
- `value`, `function` or `min_percent` in `relate` refers to the entry, or `sum` adds its values
- the entry selects created events that are not decided in the order of their time

With `different`, the events are compared once for each value of the other entry.

## relate

| Relation | Condition |
|---|---|
| `{ same: entity, of: [a, b] }` | the events occurred at the same entity |
| `{ same: { group: site }, of: [a, b] }` | the entities belong to the same group of kind `site` |
| `{ same: kind, of: [a, b] }` | the events have the same kind |
| `{ same: tag, of: [a, b] }` | the events have a common tag |
| `{ same: order_id, of: [a, b] }` | the values of `order_id` are equal |
| `{ different: entity, of: [a, b] }` | the events occurred at different entities |
| `{ shared: { group: site }, of: [a, b] }` | the entities have at least one group of kind `site` in common |
| `{ value: amount, of: a, gt: { value: amount, of: b } }` | the number `amount` of `a` is greater than the number `amount` of `b` |
| `{ sum: amount, of: a, lt: { value: amount, of: b } }` | the sum of `amount` for all events of `a` is less than the number `amount` of `b` |
| `{ linked: uses, from: a, to: b }` | one `uses` link leads from the entity of `a` to the entity of `b` |
| `{ linked: uses, from: a, to: b, hops: 3 }` | at most 3 `uses` links lead from the entity of `a` to the entity of `b` |
| `{ linked: uses, from: a, to: b, min_percent: 50 }` | the events of `b` occurred at 50 percent or more of the entities to which `uses` links lead from the entity of `a` |
| `{ cut_off: connected, from: a, to: b }` | no origin reaches the entity of `b` if the entity of `a` fails |

- `same` requires one common value for all events in `of`. Events without a
  value for the field do not match.
- `of` with one name groups the events of that entry. For example,
  `{ same: order_id, of: [x] }` evaluates `count` separately for each order.
- `different` accepts the same names as `same` and requires that the events have no
  common value. The section [different](#different) contains an example.
- `shared` accepts the same names as `same` and requires at least one common value for each
  two events. The section [shared](#shared) describes the difference from `same`.
- A relation between two or more entries requires at least one entry without
  `count`.
- If a value is named `entity`, `kind` or `tag`, use `{ value: entity }`.
- An entity is also cut off by its own failure. An unreachable device is therefore a
  possible cause of its own event.
- `cut_off` considers all paths. An entity with a remaining path to an origin is
  not cut off. Each failure is evaluated separately, without the failures of
  other entities.

### different

`{ same: { group: line }, of: [a, b] }` also matches two events at the same machine.
Add `different` if the events must occur at different machines of the line:

```yaml
rules:
  - id: jam-spreads
    events:
      - { as: first, kind: jam }
      - { as: next, kind: jam, count: { gte: 1 } }
    relate:
      - { same: { group: line }, of: [first, next] }
      - { different: entity, of: [first, next] }
    time:
      - { from: first, to: next, max: 5m }
    emit: { kind: line_jam, entity: first }
```

- `of` contains at least two entries, and at most one of them can have `count` or
  `sum`, including `count: 0`. Each event of this entry is compared with the events
  of the other entries. The events of this entry are not compared with each other.
  `distinct` counts the different values among them.
- Three entries without `count` must have three different values.
- Events with several values, such as tags or groups, must not have any of these
  values in common.
- Events without a value for the field do not match. With `count: 0`, such an event
  does not prevent the result.
- `ignore` does not affect `different`.

### shared

If an entity can belong to several groups, or to no group, `shared` relates it to all other
members of its groups. The following rules match if a machine jams, depending on the other
machines of its lines:

```yaml
rules:
  - id: neighbors-slow
    events:
      - { as: jam, kind: jam }
      - { as: slow, kind: slow, count: { gte: 1 } }
    relate:
      - { shared: { group: line }, of: [jam, slow] }
      - { different: entity, of: [jam, slow] }
    time:
      - { from: jam, to: slow, max: 5m }
    emit: { kind: neighbors_slow, entity: jam }

  - id: neighbors-normal
    events:
      - { as: jam, kind: jam }
      - { as: slow, kind: slow, count: 0 }
    relate:
      - { shared: { group: line }, of: [jam, slow] }
      - { different: entity, of: [jam, slow] }
    time:
      - { from: jam, to: slow, max: 5m }
    emit: { kind: neighbors_normal, entity: jam }
```

| Machine with `jam` | `shared` | `same` |
|---|---|---|
| belongs to two lines, and a machine in each of them is slow | one result with both `slow` events | one result for each line |
| belongs to no line | the machine has no neighbors, and `neighbors-normal` has a result | no result |

- `of` contains at least two entries, and at most one of them can have `count` or `sum`,
  including `count: 0`. Each event of this entry is compared with the events of the other
  entries. The events of this entry are not compared with each other.
- Three entries without `count` require a common value for each two of them. The common
  values can be different.
- An event without a value for the field has no value in common with other events, including
  events at the same entity.
- `shared` is also suitable for tags. For fields with a single value, such as `entity`, it
  is equivalent to `same` between events with a value.

### min_percent

`count` requires a fixed number of events or entities. `min_percent` requires a minimum percentage
of the entities that the relation can reach. The following rule matches if at least half of the
machines that a pump supplies stop after a loss of pressure, for a pump with 4 machines as well
as for a pump with 40 machines:

```yaml
rules:
  - id: pressure-loss-stops-machines
    events:
      - { as: loss, kind: pressure_loss }
      - { as: stop, kind: machine_stopped, count: { gte: 2, distinct: entity } }
    relate:
      - { linked: supplies, from: loss, to: stop, min_percent: 50 }
    time:
      - { from: loss, to: stop, max: 5m }
    cause: loss
```

- The key is available for `linked` and for `same` with a `group`. The relation refers to exactly
  one entry with `count` or `sum`.
- For `linked`, 100 percent are all entities that are linked to the entity of the other entry
  within `hops`. For `same`, 100 percent are all members of the group, including the entity of
  the other entry. Entities without an event are included.
- Each entity is counted once, regardless of the number of its events. If the entry has a `span`,
  the entities must reach the percentage within this time.
- `count` is a separate condition. In the example, a single stopped machine does not match, even
  if the pump supplies only two machines.
- The value is a whole number from 1 to 100.
- The percentage is lower than expected if the topology contains related entities that never
  report the event, such as a tank that the pump also supplies. Use a separate kind of link or a
  separate kind of group for the entities that report it.

### value of two events

`value` compares the numbers of two events. The following rule matches if a refund exceeds
the payment:

```yaml
rules:
  - id: refund-exceeds-payment
    events:
      - { as: paid, kind: paid }
      - { as: refund, kind: refund }
    relate:
      - { same: order_id, of: [paid, refund] }
      - { value: amount, of: refund, gt: { value: amount, of: paid } }
    time:
      - { from: paid, to: refund, max: 30d }
    emit: { kind: wrong_refund, entity: refund, keep: [order_id] }
```

| Key | Condition |
|---|---|
| `gt` | the first number is greater than the second |
| `gte` | the first number is greater than or equal to the second |
| `lt` | the first number is less than the second |
| `lte` | the first number is less than or equal to the second |

- Each relation has exactly one of the four keys. A lower and an upper limit require two
  relations. A constant limit is part of the [entry](#value).
- The two values can have different names, for example
  `{ value: used, of: a, gte: { value: capacity, of: b } }`.
- `of` contains one name. The two names must be different.
- An event without the value, or with a text instead of a number, does not match. With
  `count: 0`, such an event does not prevent the result.
- At most one of the two entries can have `count` or `sum`, including `count: 0`. Each event
  of this entry is compared separately, and only events that satisfy the comparison are
  counted.
- An entry with `silent: allowed` is not accepted, because its event can be missing.
- `tolerance` and `tolerance_percent` accept a [small difference](#tolerance). Other calculations,
  such as the product of two values, require a [function](#function).

### sum of several events

`sum` in `relate` adds the numbers of all events of one entry and compares the sum with the
number of another event. An order can be shipped in several parts, and one bill follows. The
following rule matches if the bill exceeds the sum of the shipped amounts:

```yaml
rules:
  - id: billed-more-than-shipped
    events:
      - { as: bill, kind: billed }
      - { as: shipment, kind: shipped, count: { gte: 1 } }
    relate:
      - { same: order_id, of: [bill, shipment] }
      - { sum: amount, of: shipment, lt: { value: amount, of: bill } }
    time:
      - { from: shipment, to: bill, max: 30d }
    emit: { kind: billed_more, entity: bill, keep: [order_id] }
```

| Shipped | Billed | Result |
|---|---|---|
| 600 and 400 | 1000 | none |
| 600 | 1000 | `billed_more` |

The relation `value` would compare each shipment separately and report both orders.

- The keys `gt`, `gte`, `lt` and `lte` have the same meaning as for
  [`value`](#value-of-two-events), with the sum as the first number.
- The sum contains all events that satisfy the other conditions of the rule.
- The entry of the sum requires `count` or `sum`, without `span`. The other entry has a single
  event.
- Without any event in the entry of the sum, the rule does not match. A rule with `count: 0`
  reports this case.
- The comparison is decided when the time limits have passed, because a later event can change
  the sum. Until then, the rule is [pending](#pending-rules). In the example, no shipment can
  follow the bill, so that the comparison is decided at the time of the bill.
- Events without the value, and events with a text instead of a number, are not counted and
  not added. Events with the same `source` and the same number are added once.
- Decimal numbers are compared without visible rounding errors: the sum of 0.1 and 0.2 is not
  greater than 0.3.

### tolerance

`tolerance` and `tolerance_percent` accept a small difference in the relations `value` and `sum`, for
example from rounding. The following rule matches if a bill exceeds the shipped amount by more
than 2 percent:

```yaml
rules:
  - id: billed-more-than-tolerance
    events:
      - { as: shipment, kind: shipped }
      - { as: bill, kind: billed }
    relate:
      - { same: order_id, of: [shipment, bill] }
      - { value: amount, of: bill, gt: { value: amount, of: shipment }, tolerance_percent: 2 }
    time:
      - { from: shipment, to: bill, max: 30d }
    emit: { kind: billed_more, entity: bill, keep: [order_id] }
```

| Shipped | Billed | Result |
|---|---|---|
| 1000 | 1020 | none |
| 1000 | 1021 | `billed_more` |

| Key | Accepted difference |
|---|---|
| `tolerance` | a number in the unit of the values |
| `tolerance_percent` | a percentage of the value in `gt` or `lt`. If this value is negative, its absolute value applies |

- With `gt`, the first number must exceed the second by more than the tolerance. With `lt`, it
  must be less than the second by more than the tolerance. A difference that is equal to the
  tolerance is accepted, and the rule does not match.
- The keys require `gt` or `lt`, and a relation has at most one of them. The number must not be
  negative and can be a [setting](#settings).
- A rule for differences in both directions requires two rules, one with `gt` and one with `lt`.
- Decimal numbers are compared without visible rounding errors: 1.1 and 1.0 differ by 0.1, and
  `tolerance: 0.1` accepts this difference.

### function

A condition that the other relations do not support can be implemented as a Rust
function. The rule refers to the function by name. The following rule matches if
a bill exceeds the number of ordered pieces multiplied by their price:

```yaml
rules:
  - id: billed-more-than-ordered
    events:
      - { as: order, kind: ordered }
      - { as: bill, kind: billed }
    relate:
      - { same: order_id, of: [order, bill] }
      - { function: exceeds_order, of: [bill, order] }
    time:
      - { from: order, to: bill, max: 30d }
    emit: { kind: billed_more, entity: bill, keep: [order_id] }
```

The application registers the function before it reads the rules:

```rust
let functions = Functions::new().with("exceeds_order", |events| {
    let number = |event: &Event, name| event.value(name).and_then(|value| value.as_number());
    let [bill, order] = [events[0], events[1]];
    match (number(bill, "amount"), number(order, "pieces"), number(order, "price")) {
        (Some(amount), Some(pieces), Some(price)) => amount > pieces * price,
        _ => false,
    }
});
let rules = RuleSet::from_yaml_with(text, functions)?;
```

- The function receives one event for each name in `of`, in the same order, and
  returns `true` if the condition is satisfied.
- `of` with one name evaluates each event of that entry separately.
- At most one entry in `of` can have `count` or `sum`, including `count: 0`. The
  function is called for each event of this entry separately, and only events
  with the result `true` are counted.
- If no event of an entry with `count: 0` satisfies the other relations and time
  limits, the event is absent, and the function is not called.
- An entry with `silent: allowed` is not accepted, because its event can be
  missing.
- The function must return the same result for the same events. A function that
  reads the current time or external data can change the result between two
  evaluations of the same events.
- A panic in the function is not caught. It ends the run without a result and continues
  in the application. The function should return `false` for events with missing or
  unexpected values, as in the example.
- A name without a registered function is an error. The `chainette` command
  cannot register functions and rejects such rules.

## time

`{ from: a, to: b, max: 10m }` requires `b` to occur between 0 and 10 minutes
after `a`. `min` sets the lower limit. Both limits are inclusive.

A negative `min` accepts events in reverse order. To compensate for clock
differences of up to one minute, extend both limits: `min: -1m, max: 11m`.

Durations are integers with one of the units `ms`, `s`, `m`, `h` or `d`.
Combined units are not supported: use `90m` instead of `1h30m`.

Time limits must connect all entries of a rule, either directly or through
entries other than `count: 0`.

The absence of an event is confirmed after the time limit has passed. Each
evaluation receives the time up to which the events are complete. If a shipment
is expected within 48 hours of a payment, the rule produces no result before the
48 hours have passed. Until then, the rule is reported as [pending](#result).

An absent event can also precede another event. The following rule matches a disk
peak without a backup in the previous 30 minutes:

```yaml
rules:
  - id: disk-peak-without-backup
    events:
      - { as: peak, kind: disk_peak }
      - { as: backup, kind: backup_start, count: 0 }
    relate:
      - { same: entity, of: [backup, peak] }
    time:
      - { from: backup, to: peak, max: 30m }
    emit: { kind: unplanned_disk_load, entity: peak }
```

## cause and emit

`cause: a` defines `a` as the cause of all other events of the rule. The entry
must not have a `count`. The section [Result](#result) describes the selection
between several causes, and [prefer_largest](#prefer_largest) selects one of several equal causes
by a value.

`emit` creates an event that other rules can use:

| Key | Description |
|---|---|
| `kind` | kind of the created event |
| `entity` | name of the entry that provides the entity (the latest event, if there are several) |
| `keep` | names of the values to copy |
| `at` | name of the entry that provides the time (default: the time at which all conditions were satisfied) |

- Without `at`, the time of the created event is the time at which all conditions were
  satisfied: the time of the event, the time at which a `count` or a `sum` was reached,
  the end of the time limit for an absent event, or the end of `within` for a comparison
  with `peers`. If there are several conditions, the latest of these times is used.
- Further events of a `count` are added to the result and do not change the time of the
  created event. For example, the third of five restarts determines the time for
  `count: { gte: 3 }`. If a negative number reduces a `sum` below its limit, the time is
  the one at which the limit was reached again.
- Values in `keep` are copied from the event that provides the entity. If this
  event does not have the value, the latest event with the value is used.
- The created event has no tags.
- The entity is always the entity of an event. The name of a group, such as a site, is
  not part of the created event.
- A rule produces one result for each matching event of an entry without
  `count`, also if the results contain the same events. If all entries have a
  `count`, the rule produces one result for each group of events.
- If two entries without `count` match the same two events in both orders, the rule
  produces one result for each entity.

```yaml
rules:
  - id: paid-not-shipped
    events:
      - { as: paid, kind: paid }
      - { as: shipped, kind: shipped, count: 0 }
    relate:
      - { same: order_id, of: [paid, shipped] }
    time:
      - { from: paid, to: shipped, max: 48h }
    emit: { kind: shipment_overdue, entity: paid, keep: [order_id] }

  - id: many-overdue-shipments
    events:
      - { as: o, kind: shipment_overdue, count: { gte: 10 }, span: 1d }
    relate:
      - { same: entity, of: [o] }
    emit: { kind: shipping_stopped, entity: o }
```

`at` sets the time of the created event to the time of the event of an entry, for example
to the beginning of a failure that later events confirm. The entry must not have a
`count`. In the following example, a disk peak at 10:00 is confirmed by slow responses
until 10:08. The created event has the time 10:00, and the rule `job-overloads-disk`
compares this time with the start of the job:

```yaml
rules:
  - id: overloaded-disk
    events:
      - { as: peak, kind: disk_peak }
      - { as: slow, kind: slow_response, count: { gte: 3 } }
    time:
      - { from: peak, to: slow, max: 10m }
    emit: { kind: overloaded_disk, entity: peak, at: peak }

  - id: job-overloads-disk
    events:
      - { as: job, kind: job_start }
      - { as: overload, kind: overloaded_disk }
    time:
      - { from: job, to: overload, max: 5m }
    cause: job
```

- The event is created when all conditions are satisfied, in the example at 10:08. The
  report contains this time in addition to the time of the event.
- The absence of an event with `at` is confirmed after the last time at which the event can
  be created. A rule with `count: 0` for `overloaded_disk` therefore waits 10 minutes
  longer than its own time limit. The same applies to a comparison with `peers`.
- A `count` of events with `at` is reached in the order in which the events were created.

A rule is applied after the rules that create its events. The order in the file
has no effect, except in [`first_match`](#first_match). Circular dependencies between rules
are reported as errors.

### Start and end

Several connected rules can combine the start and the end of an activity. In the following
example, a job reports its start, possibly several times, and then its completion or its
failure. The result contains one `job_run` for each run and one `run_ended` for each run with an
end:

```yaml
rules:
  # A start is repeated if the job has started before and has not ended since.
  - id: repeated-start
    events:
      - { as: previous, kind: job_started }
      - { as: start, kind: job_started, once: true }
      - { as: end, kinds: [job_completed, job_failed], count: 0 }
    relate:
      - { same: entity, of: [previous, start, end] }
    time:
      - { from: previous, to: start, min: 1ms, max: 1d }
      - { from: previous, to: end, max: 1d }
      - { from: end, to: start, max: 1d }
    emit: { kind: repeated_start, entity: start, at: start }

  # Each start that is not repeated begins a run.
  - id: job-run
    events:
      - { as: start, kind: job_started }
      - { as: repeated, kind: repeated_start, count: 0 }
    relate:
      - { same: entity, of: [start, repeated] }
    time:
      - { from: start, to: repeated, max: 0s }
    emit: { kind: job_run, entity: start, at: start }

  # Each run has one end, and each end belongs to one run.
  - id: run-ended
    events:
      - { as: run, kind: job_run, once: true }
      - { as: end, kinds: [job_completed, job_failed], once: true }
    relate:
      - { same: entity, of: [run, end] }
    time:
      - { from: run, to: end, max: 1d }
    emit: { kind: run_ended, entity: run }
```

| Time | Event | Result |
|---|---|---|
| 01:00 | `job_started` | `job_run` |
| 01:05 | `job_started` | `repeated_start` |
| 01:20 | `job_completed` | `run_ended` for the run of 01:00 |
| 02:00 | `job_started` | `job_run` |
| 02:10 | `job_failed` | `run_ended` for the run of 02:00 |

- In `repeated-start`, the two time limits of `end` select the ends between both starts. An end
  between them begins a new run. Because of `min: 1ms`, two starts at the same time are two
  runs. Without this limit, each of them would repeat the other, and neither would begin a run.
- In `job-run`, `max: 0s` compares events of the same time. This requires `at: start` in
  `repeated-start`.
- In `run-ended`, [`once`](#once) for both entries prevents that a run has several ends, or that
  an end belongs to several runs.
- The limit of one day in `run-ended` is the maximum duration of a run. In `repeated-start`, it
  is the maximum time between two starts of the same run.
- Further rules can use `job_run`, for example with `count: 0` for an end within an hour. The
  directory [examples/jobs](https://github.com/CharmingGroot/chainette/tree/main/examples/jobs)
  contains such a rule with events and expected results.

## first_match

`first_match` is an item of `rules` that contains an ordered list of rules. For each base
event, only the first matching rule of the list has a result. The base event is the event of
the entry in `entity`.

```yaml
rules:
  - first_match:
      - id: short-job
        events: [{ as: job, kind: job_done, value: { minutes: { lt: 10 } } }]
        emit: { kind: short_job, entity: job }

      - id: medium-job
        events: [{ as: job, kind: job_done, value: { minutes: { lt: 60 } } }]
        emit: { kind: medium_job, entity: job }

      - id: other-job
        events: [{ as: job, kind: job_done }]
        emit: { kind: long_job, entity: job }
```

A job of 5 minutes satisfies the conditions of all three rules, and only `short-job` has a
result. The last rule has no further conditions and applies to all remaining jobs.

- Each rule requires `emit`. The entry in `entity` must not have a `count`.
- If the first matching rule has several matches with the same base event, all of these
  matches have a result.
- A rule has a result as soon as none of the previous rules can match the base event any
  more. If a previous rule accepts an error within 10 minutes after the job, the following
  rules are [pending](#pending-rules) for 10 minutes. Their matches are listed as
  [provisional results](#provisional) in this time. A previous rule is not considered if its
  entry in `entity` excludes the base event by kind, tag or a numeric limit, or if the event
  is outside of its [period](#enabled-and-valid).
- Without `at`, the time of the created event includes this waiting time.
- If a previous rule is [skipped](#skipped-rules), the following rules are skipped as well.
- A rule cannot use the events of a following rule of the same list. This is reported as a
  circular dependency.
- The rules of a list are in one file. A list cannot contain another list. A file can contain
  several lists and other rules.

## unique_match

`unique_match` is an item of `rules` that contains a list of rules of which at most one is
expected to match a base event. If several rules match, all results remain, and the report
contains a [warning](#warnings). The base event is defined as in [`first_match`](#first_match).

```yaml
rules:
  - unique_match:
      - id: small-order
        events: [{ as: order, kind: order, value: { amount: { lte: 100 } } }]
        emit: { kind: small_order, entity: order }

      - id: large-order
        events: [{ as: order, kind: order, value: { amount: { gte: 100 } } }]
        emit: { kind: large_order, entity: order }
```

An order with an amount of exactly 100 satisfies the conditions of both rules:

```text
warning: rules `small-order`, `large-order`: several rules of `unique_match` match the same event (event `o1`)
```

- The results are the same as for separate rules. The order of the rules has no effect on them.
- The report contains one warning for each combination of rules that match the same event.
- An [excluded result](#exceptions) is also a match. [Pending](#pending-rules) matches,
  [skipped](#skipped-rules) rules and [disabled](#enabled-and-valid) rules are not considered.
- Each rule requires `emit`. The entry in `entity` must not have a `count`.
- The rules of a list are in one file. A list cannot contain another list.

## provisional

A rule has a result only after no later event can change it. With `provisional: true`, the
report also lists a match before this time:

```yaml
rules:
  - first_match:
      - id: aborted-job
        provisional: true
        events:
          - { as: s, kind: job_started }
          - { as: a, kind: job_aborted }
          - { as: c, kind: job_completed, count: 0 }
        relate: [{ same: job, of: [s, a, c] }]
        time: [{ from: s, to: a, max: 1d }, { from: s, to: c, max: 1d }]
        emit: { kind: aborted_job, entity: s, at: s }

      - id: slow-job
        events:
          - { as: s, kind: job_started }
          - { as: c, kind: job_completed, count: 0 }
        relate: [{ same: job, of: [s, c] }]
        time: [{ from: s, to: c, max: 5m }]
        emit: { kind: slow_job, entity: s, at: s }
```

A job that was aborted can be started again and completed within one day. Without
`provisional`, an aborted job is therefore reported one day after its start.

| Job | Provisional result | Result after one day |
|---|---|---|
| started at 10:00, aborted at 10:02 | `aborted-job` from 10:02 | `aborted-job` |
| started at 10:00, no further event | `slow-job` from 10:05 | `slow-job` |
| started at 10:00, aborted at 10:02, completed at 10:20 | `aborted-job` from 10:02, `slow-job` from 10:20 | `slow-job` |

`slow-job` does not contain the key. Its conditions are decided after 5 minutes, and it only
waits for `aborted-job`. A match that only waits for previous rules in
[`first_match`](#first_match) is always listed as a provisional result.

- `provisional: true` is suitable for a rule that applies as soon as its events have occurred,
  and that a later event can cancel. A rule that applies because time has passed does not
  require the key. With the key, `slow-job` would be listed as soon as a job starts.
- In `first_match`, only the first of these rules is listed for each base event. A previous
  rule that is only pending does not prevent this. A previous rule with a result does.
- Each entry contains the event that the rule creates if no other events occur, the matched
  events and the time of the decision. Without `at`, the time of the event is the time of the
  decision.
- A provisional result is not a result of the rule. Other rules cannot use its event, its
  events are listed as unexplained, and the rule is also listed as
  [pending](#pending-rules).
- An [exception](#exceptions) also excludes a provisional result, and the following rules in
  `first_match` do not replace it. It is not listed under the excluded results before the rule
  is decided.
- The key requires `emit`.

## enabled and valid

A rule can be disabled, or limited to the events of a period, without a change of its
conditions:

```yaml
rules:
  - id: old-disk-check
    enabled: false
    events: [{ as: d, kind: disk_full }]
    emit: { kind: disk_problem, entity: d }

  - id: migration-check
    valid: { until: 2026-03-01T00:00:00Z }
    events: [{ as: c, kind: copy_failed }]
    emit: { kind: migration_problem, entity: c }
```

A rule with `enabled: false` is validated like any other rule, but it has no results. The other
rules are evaluated as if the file did not contain the rule. In [`first_match`](#first_match),
the next rule applies. A rule that uses the events of a disabled rule treats them as absent. The
[result](#result) lists the disabled rules.

`valid` contains `from`, `until` or both. `from` is included, and `until` is excluded.

- The entry in `entity` or `cause` selects only events of the period. If the entry has a
  `count` or a `sum`, only these events are included.
- The period does not apply to the other entries and to the group members of
  [`peers`](#value). The end of a job that started within the period can be later than `until`.
- The period refers to the time of the event. A repeated run with the same events has the same
  result, also after the end of the period.
- For a cause without an event, the period refers to the first event that the cause explains.
  An event of the cause outside of the period also prevents a cause without an event.
- In `first_match`, the following rules apply to events outside of the period without a delay.

An [exception](#exceptions) with a period excludes the results of the period and lists them. A
rule has no results outside of its own period, and the report does not list them.

## context

`context` lists the kinds of events that do not require an explanation, such as
the start of a scheduled job. Rules can use these events, but the result does
not list them as unexplained.

```yaml
context: [backup_start]
```

## ignore

`ignore` excludes values from `same` and `shared`. This prevents a value shared by unrelated
events, such as a guest customer or a proxy address, from relating these events.

```yaml
ignore:
  - { same: customer, values: [guest, "0"] }
  - { same: address, above: 500 }
rules:
  - id: repeated-refunds
    events:
      - { as: r, kind: refund, count: { gte: 3 }, span: 1d }
    relate:
      - { same: customer, of: [r] }
    emit: { kind: refund_series, entity: r, keep: [customer] }

  - id: failures-from-one-address
    events:
      - { as: f, kind: request_failed, count: { gte: 5 }, span: 10m }
    relate:
      - { same: address, of: [f] }
    emit: { kind: repeated_failures, entity: f, keep: [address] }
```

| Key | Description |
|---|---|
| `same` | field, in the same form as in `relate` |
| `values` | texts or numbers to exclude (texts that consist of digits require quotes) |
| `above` | excludes each value that occurs in more than this number of input events |

`same` and `shared` treat an excluded value as missing. `distinct` is not affected. The
result lists the values excluded by `above`. No limit applies by default.

## exceptions

`exceptions` excludes results of rules, for example for a test machine or during planned
maintenance. The list can be in the file of the rules or in a separate file.

```yaml
exceptions:
  - rules: [disk-full]
    entities: [test-1]
    reason: test machine

  - values: { user: [guest] }
    reason: shared account

  - entities: [web-1]
    valid: { from: 2026-01-10T01:00:00Z, until: 2026-01-10T03:00:00Z }
    reason: planned maintenance

rules:
  - id: disk-full
    events: [{ as: d, kind: no_space }]
    emit: { kind: disk_full, entity: d }

  - id: repeated-failures
    events: [{ as: f, kind: login_failed, count: { gte: 3 }, span: 5m }]
    relate: [{ same: user, of: [f] }]
    emit: { kind: repeated_failures, entity: f, keep: [user] }
```

| Key | Description |
|---|---|
| `rules` | ids of the rules. Without this key, the exception applies to all rules |
| `entities` | entities, of which one must be the entity of the event |
| `values` | names of values with a list of texts or numbers, of which one must be the value of the event |
| `valid` | period with `from`, `until` or both. `from` is included, and `until` is excluded |
| `reason` | reason for the exception, required |

At least one of `entities`, `values` and `valid` is required. An exception applies if all given
conditions are satisfied. The conditions refer to the event of the entry in `entity` or
`cause`:

- If the entry has a `count`, each of its events must satisfy the conditions.
- The period refers to the time of the event. A repeated run with the same events has the
  same result, also after the end of the period.
- A cause without an event has an entity but no values. The period refers to the first event
  that the cause explains.

An exception applies to the result of a rule. The events remain available to all rules, so that
a rule with `count: 0` does not treat them as absent. An excluded result has the following
effects:

- The result lists it under the excluded results with the reason. Its events are not
  unexplained. If several exceptions apply, the first reason in alphabetical order is listed.
- `emit` creates no event, and other rules cannot use the result. A rule with `count: 0` for the
  created event treats it as absent. An exception without `rules` prevents this for events at
  the same entity.
- In [`first_match`](#first_match), the following rules have no result for the event.
- `cause` creates no link. If all causes of an event are excluded, the event is not part of an
  incident. Otherwise, another cause is selected.
- A pending rule is listed as pending, without a [provisional result](#provisional). The
  exception applies as soon as the rule is decided.

Texts are case-sensitive, and a number such as `7` is not equal to the text `"7"`. `explain`
names the exception that excludes a result.

## weights

The selected cause of an incident is the cause that explains the most events. `weights` defines
that some events count more than others, for example according to the length of a delay:

```yaml
weights:
  - { kinds: [delivery_late, order_late], value: days_late }
  - { kind: line_stopped, weight: 5 }
rules:
  - id: late-delivery-delays-orders
    events:
      - { as: delivery, kind: delivery_late }
      - { as: effect, kinds: [order_late, line_stopped], count: { gte: 1 } }
    relate: [{ same: supplier, of: [delivery, effect] }]
    time: [{ from: delivery, to: effect, max: 7d }]
    cause: delivery
```

| Key | Description |
|---|---|
| `kind` or `kinds` | kinds of the events |
| `weight` | weight of each event, a number from 0 to 1000000 |
| `value` | name of a value that determines the weight |

Each entry has either `weight` or `value`. With `value`, the weight is log2(1 + value). The weight
increases by about 1 if a large value doubles, so that a single extreme value does not exceed all
other events:

| Value | 0 | 1 | 3 | 7 | 30 | 1000 |
|---|---|---|---|---|---|---|
| Weight | 0 | 1 | 2 | 3 | 4.954 | 9.967 |

`weights` has the following effects:

- The cause with the largest total weight is selected. The total contains the input events that the
  cause explains and the event of the cause itself.
- The incidents are sorted by the weight of the selected cause, the largest first. Incidents with
  the same weight are sorted by time.
- The result contains the weight of each cause, rounded to three decimals.

The following rules apply:

- An event has the weight 1 if its kind is not listed, or if it does not have the value or has a
  text in it. A negative value is treated as 0.
- An event with the weight 0 is still explained and part of the incident.
- A created event only has a weight as a cause. As an effect, the events from which it was created
  are counted. With `value`, the rule that creates the event must contain the value in `keep`.
- The numbers are compared without a unit. The values of different kinds must therefore be
  comparable, for example days in both kinds, or multiples of the usual value.
- Many events with a small weight can exceed a few events with a large weight.
- `weights` can be in the file of the rules or in a separate file. A kind that is listed twice, or
  that no rule selects, is an error.
- `weights` does not affect which rules match or which events are explained. Without `weights`, the
  number of events selects the cause, and the incidents are sorted by time.

## settings

`settings` defines named values for the limits of the rules. A rule refers to a setting with
`$` and its name:

```yaml
settings:
  job_limit: 5m
  retries: 3
rules:
  - id: long-job
    events:
      - { as: start, kind: job_started }
      - { as: end, kind: job_finished, count: 0 }
    relate: [{ same: job, of: [start, end] }]
    time: [{ from: start, to: end, max: $job_limit }]
    emit: { kind: long_job, entity: start }
  - id: repeated-job
    events:
      - { as: retry, kind: job_retried, count: { gte: $retries }, span: $job_limit }
    relate: [{ same: job, of: [retry] }]
    emit: { kind: repeated_job, entity: retry }
```

The value of a setting is a time, such as `5m`, or a number. The name can contain letters,
digits, `_` and `-`. The following keys accept a setting:

| Type | Keys |
|---|---|
| time | `min` and `max` in `time`, `span`, `within` |
| number | `gt`, `gte`, `lt`, `lte`, `weight` |
| whole number | `gte` in `count`, `hops`, `above` |

In all other places, `$` has no special meaning. A calculation is not supported. For
example, the limits `-5m` and `5m` require two settings.

The value in the rule file is the default. A separate file can replace it, so that the same
rules can be applied with other limits:

```yaml
job_limit: 7m
```

```sh
chainette run --rules rules.yaml --settings north.yaml events.jsonl
```

A setting that the file does not contain has its default value. The report lists the applied
values of all settings, including the default values.

The following cases are errors:

- A rule refers to a setting that is not defined, or whose type or value the key does not
  accept.
- No rule and no entry of `ignore` or `weights` refers to a setting.
- The separate file contains a setting that the rule files do not define, or a time in place
  of a number, or a number in place of a time.
- A rule is not valid with the applied value.

In the library, `Settings` contains the values that replace the defaults, and
`RuleSet::from_yaml_files_with` applies them. `RuleSet::settings` and `Report::settings`
return the applied values.

## meta

`meta` describes a rule file. All keys are optional.

```yaml
meta:
  type: rules
  name: Disk load
  description: Slow responses after a disk peak
  owner: infrastructure
```

| Key | Description |
|---|---|
| `type` | content of the file. The only type is `rules`, which is the default |
| `name` | short name |
| `description` | purpose of the rules |
| `owner` | person or team responsible for the file |

`name`, `description` and `owner` have no effect on the result. `chainette check` prints
them. The version of a rule is defined by its key `version`, which is included in the
result.

## Several files

The rules can be divided into several files of one directory and its subdirectories:

```text
rules/
  shared/ignore.yaml
  disk/peaks.yaml
  network/links.yaml
```

The result is identical to the result of one file with the content of all files. The
names and the order of the files have no effect.

- Rules can use events that are created by rules of another file.
- `context` and `ignore` apply to the rules of all files. If several files define
  `above` for the same field, the lowest limit applies.
- `exceptions` can refer to the rules of all files.
- `settings` apply to the rules of all files. Each setting is defined in exactly one file.
- The id of a rule must be unique in all files. A rule cannot replace a rule of another
  file.
- A file can contain only `context`, `ignore`, `exceptions`, `settings` and `meta`. At least one
  file must contain a rule.
- Every YAML file in the directory must be a rule file. The topology, the events, the expected
  result and the file with the values of the settings are stored outside the directory.

The topology can be divided into several files of another directory:

- The topology contains the links, the groups and the other entries of all files. A group can
  have members in several files.
- An entry can refer to a link kind or an entity of another file.
- The same entry can be in several files. If `dependent` contains different values for the same
  link kind, the files are invalid.

[CLI.md](CLI.md#rule-files) describes which files are read. In the library,
`RuleSet::from_yaml_files` and `Topology::from_yaml_files` read several texts.

## Size of a file

A rule file or a topology file can contain up to 2,000,000 keys, values, lists and mappings, and
up to 64 MiB of keys and values. A link has four of them, so that a topology file can contain
approximately 500,000 links. The limit applies to each file. Larger rule sets and topologies can
be [divided into several files](#several-files).

## Result

The result of a run contains:

| Part | Content |
|---|---|
| incidents | events with a common cause |
| findings | events created with `emit` that no other rule uses |
| provisional results | results that apply to the current events and that a later event can change, see [provisional](#provisional) |
| pending rules | matches that depend on events after the time of the evaluation |
| excluded results | results that match one of the [exceptions](#exceptions), with the reason |
| unexplained events | input events that are not part of an incident, a created event or an excluded result, except for `context` kinds |
| ignored values | values excluded by `above` |
| skipped rules | rules without a result, because they exceed the limit for comparisons or depend on such a rule |
| disabled rules | rules with [`enabled: false`](#enabled-and-valid) |
| warnings | possible errors in the rules, the topology or the events |
| settings | applied values of the [settings](#settings) |

An incident contains the explained events, the possible causes and the links
between them. Each link includes the id and the version of the rule.

Causes and effects are combined across rules. If a pressure loss causes
overheating, and the overheating causes defects, the pressure loss is the cause of
all these events. A created event is explained if all events that it was created
from are explained.

If several causes explain the same event, they are ranked as follows:

1. The cause that explains the most input events is selected.
2. If the numbers are equal, a cause with an event ranks higher than a cause
   without an event.
3. If the causes are still equal and their rules contain [`prefer_largest`](#prefer_largest), the
   causes with the largest value are selected.
4. If several causes remain, the incident is reported as a tie with all of these causes.

With [`weights`](#weights), the total weight replaces the number of events in the first two steps.

Each explained event belongs to one incident. The incident also lists the other
causes that explain at least one of its events. If such a cause explains further
events, these events form a separate incident.

A failure without an event often results in a tie. If only one device is
unreachable, a failure of the device and a failure of each device on its only path
explain the event equally well. Additional rules, such as a rule for events of
neighboring devices, resolve the tie.

### Resolving a tie

If one event causes another, both often explain the same further events. For example, a changed
setting restarts a server, and both the change and the restart explain the errors of the server.
The library does not use the order of the two events to select a cause, so that they are tied.

A rule that describes the relation between the two events resolves the tie. The cause then
explains one more event than its effect:

```yaml
rules:
  - id: change-causes-errors
    events:
      - { as: change, kinds: [setting_changed, restarted] }
      - { as: errors, kind: errors, count: { gte: 1 } }
    relate: [{ linked: uses, from: errors, to: change, hops: 3 }]
    time: [{ from: change, to: errors, max: 10m }]
    cause: change

  - id: restart-causes-errors
    events:
      - { as: restart, kind: restarted }
      - { as: errors, kind: errors, count: { gte: 1 } }
    relate: [{ same: entity, of: [restart, errors] }]
    time: [{ from: restart, to: errors, max: 10m }]
    cause: restart

  - id: change-causes-restart
    events:
      - { as: change, kind: setting_changed }
      - { as: restart, kind: restarted }
      - { as: errors, kind: errors, count: { gte: 1 } }
    relate:
      - { linked: uses, from: restart, to: change }
      - { linked: uses, from: errors, to: change, hops: 3 }
    time:
      - { from: change, to: restart, max: 1m }
      - { from: change, to: errors, max: 10m }
    cause: change
```

- Without the third rule, the change and the restart are tied.
- The entry `errors` in the third rule is optional. Without it, each change that restarts a server is
  reported as an incident, even if no errors occur.

If the two events are independent of each other, [`prefer_largest`](#prefer_largest) can select one
of them by a value.

### prefer_largest

Two suppliers deliver parts for the same order. One of them delivers 3 items too few and the other
900, and the order is late. Both deliveries explain the late order equally well.
`prefer_largest` next to `cause` names a value of the cause. If several causes are equal, the
cause with the largest number in this value is selected:

```yaml
rules:
  - id: shortage-delays-order
    events:
      - { as: shortage, kind: delivery_short }
      - { as: late, kind: order_late }
    relate: [{ same: order_id, of: [shortage, late] }]
    time: [{ from: shortage, to: late, max: 2d }]
    cause: shortage
    prefer_largest: missing_items
```

- The value is only compared between causes that explain the same number of events, or that have the
  same weight with [`weights`](#weights). A cause that explains more events is selected regardless of
  its value.
- If several causes have the largest number, they remain tied, and the causes with a smaller number
  are not selected. For example, an event and the event that `emit` creates from it have the same
  number if the value is in `keep`.
- All causes remain tied if one of them has no event or no number in this value.
- All rules that link the equal causes to events must name the same value. Otherwise, all causes
  remain tied.
- The numbers are compared without a unit. The values of all kinds of causes that can be equal must
  therefore have the same meaning, for example a number of items or a multiple of the usual value.
- The incident contains the name of the value and the number of each equal cause. The other causes
  remain in the list of possible causes. If they explain further events, these events form a separate
  incident.
- A cause created with `emit` has the value if the rule that creates it contains the value in `keep`.

### Ids of results

The id of a created event consists of the id of the rule and the ids of the events that
identify the result, in the order of the entries:

| Entry | Part of the id |
|---|---|
| without `count` | the event |
| with `count`, in a `same` relation that contains only entries with `count` | the first event of the group |
| with `count` in a rule in which all entries have a `count` | the first event of the group |
| other entries with `count`, absent events | none |

For example, `paid-twice#p4` is a group of payments that starts with `p4`, and
`overload#p1+s1` is a result with the single events `p1` and `s1`.

The id of a cause without an event consists of the kind, the entity and the first event
that the cause explains, such as `device_down@switch-1#u3`.

- The same result has the same id in each run if the ids of the input events are the same.
  Events that are not part of the result do not change the id.
- Further events of a `count` do not change the id. If an earlier event is added to a
  group, or if the first event is no longer part of the input, the group has a different
  first event and a different id. [`chainette diff`](CLI.md#diff) connects both results.
- If several results have the same id, `~2`, `~3` and so on are appended in the order of
  the results. This is possible if an event has several tags or groups in common with
  other events.
- A list of event ids with more than 120 bytes is replaced by a hash of 16 characters.
- An incident has no id. The id of its first cause identifies it within a run. Further
  events can result in a different first cause.

### Impact

The impact contains the entities that are affected if the entity of a cause fails. It
depends only on the topology. The rules and the events do not change it.

| Part | Entities |
|---|---|
| lost | no origin reaches the entity after the failure |
| dependent | the entity depends on the failed entity or on a lost entity, directly or over other dependent entities |
| rerouted | a shortest path from an origin leads over the failed entity, and another path remains |

In the following topology, a failure of `switch-b` has three effects: `db` is lost, `web`
is dependent and `switch-c` is rerouted.

```yaml
undirected: [connected]
dependent: { uses: from }
origins: [gateway]
links:
  - [gateway, connected, switch-a]
  - [gateway, connected, switch-b]
  - [switch-a, connected, switch-c]
  - [switch-b, connected, switch-c]
  - [switch-b, connected, db]
  - [web, uses, db]
```

- `dependent: { uses: from }` states that `web` depends on `db` in `[web, uses, db]`.
  With `{ supplies: to }`, `press` depends on `pump` in `[pump, supplies, press]`.
- Link kinds in `dependent` define no paths for the impact. All other link kinds with a
  path from an origin define lost and rerouted entities.
- Each entity is contained in one part only. The parts apply in the order of the table.
- An entity is dependent if one of the entities that it depends on is affected. The
  topology cannot state that another entity replaces it.
- Entities behind a dependent entity are not reported as lost, because it does not
  necessarily fail.
- The impact assumes a failure of the entity. A cause such as high load does not always
  have this effect.

`chainette run` prints the impact for the selected causes. It is omitted if the topology
contains neither `dependent` nor a path from an origin. `Topology::impact_of` and
[`chainette impact`](CLI.md#impact) determine the impact of any entity without rules and
events.

### Pending rules

A rule is pending if it would match without further events, but a later event can
still prevent or change the match. This applies to a rule with `count: 0` before the end of
its time limit, to a rule with the relation [`sum`](#sum-of-several-events) before the end of
its time limit, and to a rule with `peers` before the end of `within`. If the absent, added or
compared event is created with `at`, the rule is pending for longer. A rule in
[`first_match`](#first_match) is pending until the previous rules are decided. Several rules
of one list can be pending for the same event, but only one of them has a result. Each entry
contains the rule, the events found so far and the time at which the match is
decided.

- Pending rules create no event and no causal link. Their events are listed as
  unexplained unless another rule explains them or `context` contains their kind.
- A rule that uses the event of a pending rule is not listed.
- A cause without an event (`silent: allowed`) is not listed.

### Skipped rules

A rule compares events with the events that are already assigned to its entries.
The number of comparisons determines the time and the memory that the rule requires.
The limit is 1,000,000 comparisons for each rule and can be changed with
`Correlator::with_max_comparisons` or `--max-comparisons`.

- A rule above the limit has no result. Partial results are not reported.
- A rule that uses the events of a skipped rule is skipped as well. Otherwise, a rule
  with `count: 0` would treat the missing events as absent. The same applies to the
  following rules in [`first_match`](#first_match).
- All other rules have the same results as in a rule set without the skipped rules.
  Events that only a skipped rule explains are listed as unexplained.

The time limits and the relations determine the events that are compared:

| Part of the rule | Effect on the number of comparisons |
|---|---|
| `time` | only events within the time limits are compared |
| `same`, `shared` | only events with a common value are compared |
| `linked`, `cut_off` | only events at entities that the topology relates to each other are compared |
| `kind`, `tag` and `value` limits | only events that an entry selects are compared |
| `different`, `value` of two events, `function` | no effect, because each event is compared |

If several relations refer to an entry, the relation with the fewest values is used. For
tags, groups and links with several values, some of the other events within the time limits
are compared as well. The order of the entries in the rule has no effect. At each step, the
entry with the fewest events to compare is next.

The report contains a minimum for the number of comparisons that a skipped rule requires. With a
lower value of `--max-comparisons`, the rule is skipped again. For most rules with one or two
entries, the number is exact. For rules with three or more entries, with `count: 0` or with
`silent`, the actual number can be several times higher.

If a rule relates `n` events of one entity to each other, the number of comparisons
grows with the square of `n`. A shorter time limit, a relation with a more specific
field or an additional `value` limit reduces the number. For an entry with `count`,
[`max_listed_events`](#max_listed_events) prevents this growth without a change of the results.
Rules with `count: 0` or
`peers` are evaluated a second time to find pending matches, and both evaluations
are counted. The comparison with the median of a group is not counted.

### Warnings

An error in a rule, in the topology or in the events can have the effect that events do not
match, without an error message. The result contains a warning in the following cases:

| Warning | Reported if |
|---|---|
| unknown entity | an entry in `linked` or `cut_off` has an event at an entity that the topology does not contain |
| text instead of a number | an event has a text for a value in `value`, `sum`, `prefer_largest` or `weights` |
| missing field | none of the events of an entry has the value or the tag of a relation, a limit, `distinct`, `prefer_largest` or `weights`, none of their entities belongs to the required group, or no matched event has a value in `keep` |
| mixed types | `same`, `different` or `shared` compares a number with a text of the same form, such as `7` and `"7"` |
| multiple matches | several rules of [`unique_match`](#unique_match) match the same event |

```text
warning: rule `overload-slows-users`, entry `slow`: the topology does not contain the entity `Web-1` (3 events, first `e2`)
```

- Warnings do not change the result or the exit status.
- A warning is not always an error. For example, the few events of a short period can lack
  an optional value.
- Each warning contains the number of affected events and the first of them. The number of
  warnings depends on the rules and does not grow with the number of events.
- An unknown entity is reported even if other events of the entry match. An entity without
  a group is reported only if no event of the entry has such a group.
- The names of entities and values are case-sensitive.
- Skipped rules have no warnings. The values that a [function](#function) reads are not
  checked.
- An entry without events has no warning, because the absence of a kind can be normal.

## Errors

All errors in the rules are reported together. Each error includes the first
line of the rule:

```text
line 2: rule `disk-peak-with-slow-users`: no event is named `slwo`
line 14: rule `paid-not-shipped`: neither `cause` nor `emit` is given
```

Reading stops at an unknown key or a value of an invalid type.

## Limitations

The following conditions have no key in the rule format:

- calculations with the values of two events, such as a difference or a ratio
- the time between two events as a value, for example to compare two durations
- the selection of the previous or next event of a kind
- the simultaneous failure of several entities in `cut_off`

A [function](#function) can calculate with the values and compare the times of the events
of a rule. The other conditions can be computed before the events are passed to
chainette and represented by a separate event kind.
