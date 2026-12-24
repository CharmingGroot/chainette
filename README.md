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

In development. The library applies rules and returns incidents, causes and
findings, as shown in the [examples](examples). The command line is not implemented
yet. Version 0.0.1 was published to register the crate name.

- [docs/RULES.md](docs/RULES.md): reference for rule and topology files
- [docs/PLAN.md](docs/PLAN.md): scope and steps to version 0.1

## Out of scope

- collection, parsing and classification of logs
- storage
- user interfaces and notifications
- automated remediation

## License

[Apache License 2.0](LICENSE)
