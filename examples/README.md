# Examples

The examples contain synthetic data from four domains. The tests apply the rules
of each directory to its events and compare the result with `expected.yaml`.

| Directory | Features |
|---|---|
| [servers](servers) | absent events, rules that use created events, links |
| [factory](factory) | numeric limits, groups, links |
| [orders](orders) | relation by value, excluded values, pending time limits |
| [network](network) | groups, unreachable devices, clock differences |

| File | Content |
|---|---|
| `rules.yaml` | rules, described in [docs/RULES.md](../docs/RULES.md) |
| `topology.yaml` | entities, links and groups, if required by the rules |
| `events.jsonl` | one event per line |
| `expected.yaml` | time up to which the events are complete, and the created events |
