# chainette plugin for Claude Code

This plugin contains one skill, `chainette`, with instructions for writing,
validating, debugging and testing correlation rules for
[chainette](https://github.com/CharmingGroot/chainette). chainette applies the rules
to classified events and returns incidents with their causes.

## Install

```text
/plugin marketplace add CharmingGroot/chainette
/plugin install chainette@chainette
```

## Scope

The skill applies to conversations about chainette rules, topologies and results. It
uses the `chainette` command (`check`, `run`, `explain`, `test`), which is installed
separately:

```sh
cargo install chainette-cli
```

The plugin does not install software, does not access the network and does not send
data to a service.

The incidents are determined by the rules only. An agent writes and corrects the
rules, and the same rules and events always produce the same result.

## Other agents

[SKILL.md](skills/chainette/SKILL.md) is a Markdown file without functions that are
specific to Claude Code. It can be added to the instructions of another agent together
with the directory `references`.

## License

[Apache License 2.0](https://github.com/CharmingGroot/chainette/blob/main/LICENSE)
