<div align="center">

<img src="docs/images/icon.png" width="128" height="128" alt="">

# chainette

**Correlate classified events into incidents and rank their likely root causes.**

</div>

chainette is a Rust library for event correlation. The input consists of:

- events with a kind, an entity and a time
- entities and the links between them
- rules that define relations, time limits and the required number of events

An entity can be a server, a machine, an account or a payment provider. Event
kinds, link kinds and entity names are defined by the user.

The output contains incidents with their likely causes, findings such as
repeated or missing events, and the rules and paths that led to each result. A
cause can be an entity without an event, such as a switch without power.

The result is deterministic: the same events, topology and rules produce the same
output. chainette does not use language models or trained models.

## Status

In development. The library and the command line apply rules and return incidents,
causes and findings, as shown in the [examples](examples). Version 0.0.1 was
published to register the crate name and does not contain these functions.

- [docs/RULES.md](docs/RULES.md): reference for rule and topology files
- [docs/CLI.md](docs/CLI.md): reference for the command line and the event files
- [docs/PLAN.md](docs/PLAN.md): scope and steps to version 0.1

## Command line

```sh
cargo install --git https://github.com/CharmingGroot/chainette chainette-cli
```

The following command applies the rules of an example to its events:

```sh
cd examples/network
chainette run --rules rules.yaml --topology topology.yaml events.jsonl
```

The first incident of the result:

```text
incident 1: u1, u2
  cause: f1 (equipment_fault at switch-b, 2026-01-05T14:00:00Z), explains u1, u2
  other cause: equipment_fault@switch-c#1 (equipment_fault at switch-c, no event), explains u1, u2
  ...
```

`chainette explain` prints the first condition that failed for given events, and
`chainette test` compares the result with an expected result.

## Out of scope

- collection, parsing and classification of logs
- storage
- user interfaces and notifications
- automated remediation

## License

[Apache License 2.0](LICENSE)
