# Writing rules

Two files describe a system: the topology says what exists and how it is
connected, and the rules say what the events mean together. Both are YAML.
Unknown keys, unknown names and repeated keys are errors.

> In development. Files are read and checked. Events are not matched yet.

## Events

An event arrives already classified. A rule can use:

| Part of an event | Example |
|---|---|
| kind: what happened | `disk_peak` |
| entity: where it happened | `db-01` |
| time | |
| tags: further labels | `alarm` |
| values: named texts or numbers | `order_id: B7`, `celsius: 81` |

## Topology

```yaml
undirected: [connected]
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

| Key | Meaning |
|---|---|
| `links` | `[from, kind, to]`, read as a sentence: "web-01 uses db-01". The kind is any name. |
| `undirected` | link kinds that work both ways |
| `origins` | entities from which reachability is measured, for `cut_off` |
| `groups` | kind of group, then name of the group, then its members |

A rule follows links of one kind. When a relation takes several steps over
different kinds, such as "the device behind the other end of this cable", add it
as a link kind of its own when the file is written.

## A rule

```yaml
rules:
  - id: disk-peak-slows-users
    events:
      - { as: peak, kind: disk_peak }
      - { as: slow, kind: slow_response, count: { gte: 1 } }
    relate:
      - { linked: uses, from: slow, to: peak }
    time:
      - { from: peak, to: slow, max: 10m }
    cause: peak
```

"A disk peak is the cause of slow responses, up to ten minutes later, at
entities that use the one with the peak."

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | unique name, shown with every result |
| `version` | no | whole number, shown with every result; 1 when left out |
| `events` | yes | the events that take part |
| `relate` | no | how they belong together; all have to hold |
| `time` | with two or more events | when they occur; all have to hold |
| `cause` or `emit` | exactly one | what follows |

## events

| Key | Meaning |
|---|---|
| `as` | the name of the event within the rule; required |
| `kind`, `kinds` | one kind, or a list of which any fits |
| `tag`, `tags` | one tag, or a list of which any fits |
| `value` | limits for numbers |
| `count`, `span` | how many, and within what time |
| `silent` | `allowed`: the entity may have sent no event |

A kind or a tag is required. With both, both have to fit.

### One, several or none

| Written as | Stands for |
|---|---|
| no `count` | one event; the rule is checked for each |
| `count: { gte: 3 }` | all events that fit, when there are at least 3 |
| `count: { gte: 3, distinct: entity }` | the same, with at least 3 different entities |
| `count: 0` | no such event |

`distinct` takes the same names as `same` below. `span` is the time in which the
count has to be reached. It is required when the rule has no other event.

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

### value

The name of the value, then its bounds: `gt`, `gte`, `lt`, `lte`. An event
without the value, or with a text in it, does not fit.

```yaml
rules:
  - id: cold-storage-warms-up
    events:
      - { as: t, kind: temperature, value: { celsius: { gt: -10, lt: 60 } } }
    emit: { kind: storage_warm, entity: t }
```

### silent

A device that loses power sends nothing. With `silent: allowed`, the rule also
considers entities without the event. This works for the cause of a rule, with
one `kind` and a `linked` or `cut_off` relation that says which entities to
consider.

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

## relate

| Written as | Holds when |
|---|---|
| `{ same: entity, of: [a, b] }` | both occurred at the same entity |
| `{ same: { group: site }, of: [a, b] }` | their entities share a group of kind `site` |
| `{ same: kind, of: [a, b] }` | they have the same kind |
| `{ same: tag, of: [a, b] }` | they share a tag |
| `{ same: order_id, of: [a, b] }` | the value `order_id` is equal; an event without it does not fit |
| `{ linked: uses, from: a, to: b }` | the entity of `a` uses that of `b` |
| `{ linked: uses, from: a, to: b, hops: 3 }` | the same over at most 3 links |
| `{ cut_off: connected, from: a, to: b }` | when the entity of `a` fails, no origin reaches that of `b` |

- `of` with a single name groups the events of that name: `of: [x]` with
  `same: order_id` counts the events of each order separately.
- In each relation, at most one of the names may stand for several events or
  none, unless a single event is among them.
- A value that is itself called `entity`, `kind` or `tag` is written
  `{ value: entity }`.
- `cut_off` respects a second path: an entity that is still reached another way
  is not cut off.

## time

`{ from: a, to: b, max: 10m }` holds when `b` occurs at the time of `a` or up to
ten minutes later. `min` changes the lower end. A negative `min` lets `b` occur
first, which helps when clocks differ: `min: -1m`.

A time is a whole number with a unit: `ms`, `s`, `m`, `h` or `d`. Write `90m`,
not `1h30m`.

Every event has to be connected to the others by time limits, directly or
through another event that occurs.

## cause and emit

`cause: a` makes `a` the cause of all other events of the rule. It has to be a
single event.

`emit` creates a new event, which other rules can use like any other:

| Key | Meaning |
|---|---|
| `kind` | the kind of the new event |
| `entity` | the name of the event whose entity it takes; of several, the latest |
| `keep` | names of values to copy to the new event |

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

Rules are applied after the ones that create their events, whatever their order
in the file. Rules that use each other in a circle are an error.

## context

Events that only accompany others, such as the start of a planned job, can be
listed as context. They take part in rules, but are not reported as unexplained.

```yaml
context: [batch_start]
rules:
  - id: disk-peak-without-batch
    events:
      - { as: peak, kind: disk_peak }
      - { as: batch, kind: batch_start, count: 0 }
    relate:
      - { same: entity, of: [batch, peak] }
    time:
      - { from: batch, to: peak, max: 30m }
    emit: { kind: unplanned_disk_load, entity: peak }
```

## Errors

All errors in the rules are reported together, each with the line where the rule
starts:

```text
line 2: rule `disk-peak-slows-users`: no event is named `slwo`
line 14: rule `paid-not-shipped`: neither `cause` nor `emit` is given
```

An unknown key or a value of the wrong form stops the reading at that line.

## Not yet possible

The sum of a value, the comparison of one entity with others of its group, and
functions written in Rust are planned for 0.1. The comparison of the values of
two events is planned for later. Until then, compute such a condition beforehand
and pass it in as an event kind.
