<div align="center">

<img src="docs/images/icon.png" width="128" height="128" alt="">

# chainette

**Correlate classified events into incidents and rank their likely root causes.**

</div>

chainette is a Rust library. It takes three inputs:

- events that already have a type, an entity and a time
- the entities and the links between them
- rules built from a few parts: which events, how they are related, when, how
  many, and what follows

An entity can be a server, a machine, an account or a payment provider. The
engine knows no domain; every name comes from the caller.

It returns incidents with their likely causes, findings such as a repeated or
missing event, and the rule and path behind each of them. A cause can be an
entity that sent no event, such as a switch that lost power.

The same events, topology and rules always give the same result. No language
model or trained model is involved.

## Status

In development. There is no release. Rule and topology files can be read and
checked; events are not matched yet. The file format is described in
[docs/RULES.md](docs/RULES.md), the planned scope in [docs/PLAN.md](docs/PLAN.md).

## Out of scope

Collecting, parsing and classifying logs, storage, user interfaces,
notifications and automated remediation.

## License

[Apache License 2.0](LICENSE)
