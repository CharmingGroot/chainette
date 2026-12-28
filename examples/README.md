# Examples

The examples contain synthetic data from four domains. The following command
applies the rules of a directory to its events and compares the result with
`expected.yaml`:

```sh
cd network
chainette test --rules rules.yaml --topology topology.yaml events.jsonl expected.yaml
```

[docs/CLI.md](../docs/CLI.md) describes the command and the file formats.

| Directory | Features |
|---|---|
| [servers](servers) | absent events, a created event as a cause, links |
| [factory](factory) | numeric limits, groups, comparison with a group, a cause over two rules |
| [orders](orders) | relation by value, excluded values, pending time limits |
| [network](network) | groups, impact of a failure, causes without an event, a tie, clock differences |

| File | Content |
|---|---|
| `rules.yaml` | rules, described in [docs/RULES.md](../docs/RULES.md) |
| `topology.yaml` | entities, links and groups, if required by the rules |
| `events.jsonl` | events in JSON Lines format |
| `expected.yaml` | time up to which the events are complete, incidents, impacts, created events and unexplained events |
