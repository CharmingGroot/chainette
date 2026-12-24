# Examples

The examples contain synthetic data from four domains. The tests apply the rules
of each directory to its events and compare the result with `expected.yaml`.

| Directory | Features |
|---|---|
| [servers](servers) | absent events, a created event as a cause, links |
| [factory](factory) | numeric limits, groups, a cause over two rules |
| [orders](orders) | relation by value, excluded values, pending time limits |
| [network](network) | groups, causes without an event, a tie, clock differences |

| File | Content |
|---|---|
| `rules.yaml` | rules, described in [docs/RULES.md](../docs/RULES.md) |
| `topology.yaml` | entities, links and groups, if required by the rules |
| `events.jsonl` | one event per line |
| `expected.yaml` | time up to which the events are complete, incidents, created events and unexplained events |
