# Names

This document lists the names that the formats, the command, the service and the library
use. It has to be consulted before a new name is chosen.

## New names

1. A concept that already has a name keeps this name in every place. For example, the rules
   that exceed the limit of comparisons are `skipped` in the report, in `explain` and in the
   headers of the service.
2. A name that is listed with a different meaning is not used for a new concept. The words
   under [Terms](#terms) are also reserved.
3. Keys, parameters and values are written in `snake_case`, options in `kebab-case`, and types
   in `UpperCamelCase`. Headers start with `chainette-`.
4. A name does not refer to a specific domain, a time or a number, such as `one_minute_ago`.
5. Names that are common in Rust, such as `new`, `default` and `type`, are avoided for the
   results of a function.

A new name is added to the table in the same pull request. `scripts/names.py` compares the
tables with the source code.

## Terms

These words have a fixed meaning in the documentation, in messages and in names:

| Term | Meaning | Not used for |
|---|---|---|
| absent | an event that must not occur, with `count: 0` | results that are no longer part of a report |
| cause | an event or an entity that explains other events | reasons of errors |
| comparison | the evaluation of two events by a rule, or of a value with a limit | the differences between two reports, which are a diff |
| decided | later events cannot change the result | |
| disabled | a rule with `enabled: false`, which is not evaluated | rules that were skipped |
| entry | an item of `events` in a rule, which is `Pattern` in the library | rules, or links of the topology |
| excluded | an exception applies to the result, or an event is invalid | rules |
| group | the entities of a group in the topology | the events of a result |
| match | the events that satisfy a rule | |
| continue | a result refers to the same events as a result of the previous report | |
| missing | an event has no value for a field, or an entity has no path | |
| result | a created or provisional event, or a cause | the output as a whole, which is the report |
| rule set | the rules that are applied together | |
| skipped | a rule was not evaluated | events, which are excluded. The option `--skip-invalid` is an exception |
| state | whether a condition is satisfied | whether a result is provisional |

## Names

An option such as `--max-comparisons` is listed as `max_comparisons`, together with the key and
the parameter of this name.

| Name | Used in | Meaning |
|---|---|---|
| `above` | rule file | number of events after which a value of `ignore` has no effect on a relation |
| `absent` | explain | condition for an entry with `count: 0` |
| `added` | diff | current results without a previous result |
| `allowed` | rule file | value of `silent` |
| `as` | rule file | name of an entry within its rule |
| `as_of` | explain, option, parameter, report | time up to which the events are complete |
| `at` | diff, event file, report, rule file | time of an event. In `emit`, the entry that determines the time of the created event |
| `cause` | report, rule file | entry that explains the others. In a link, the id of the cause |
| `causes` | diff, report | possible causes of an incident |
| `chainette-excluded-lines` | header | number of lines that `skip_invalid` excluded |
| `chainette-rules-digest` | header | SHA-256 of the rule files, the topology files and the settings file |
| `chainette-skipped-rules` | header | number of skipped rules |
| `changed` | diff | continued results with a difference |
| `check` | command, path | validates rules |
| `common` | explain | values that all events of a `same` relation have |
| `conditions` | explain | conditions of a rule in the order of evaluation |
| `context` | rule file | kinds of events that are not listed as unexplained |
| `count` | explain, report, rule file | minimum number of events or of distinct values, or their actual number |
| `created` | report | events that rules have created |
| `current` | diff | report of the current evaluation, or the id of a result in it |
| `cut_off` | explain, rule file | relation: a failure of an entity disconnects the other |
| `decided` | diff | whether a result is decided or provisional |
| `decided_at` | diff, report | time at which all conditions of a result were satisfied |
| `dependent` | report, topology file | entities that depend on another. In the topology, the side of a link that depends on the other |
| `description` | rule file | description of a rule file |
| `diff` | command, path | determines the differences between two reports |
| `different` | explain, rule file | relation: the events have different values of a field |
| `disabled` | diff, explain, report | rules with `enabled: false` |
| `distinct` | explain, rule file | field whose distinct values are counted |
| `effect` | report | event that a cause explains |
| `emit` | rule file | event that the rule creates |
| `enabled` | rule file | `false` disables a rule |
| `entities` | rule file | entities of an exception |
| `entity` | diff, event file, explain, report, rule file | object to which an event refers |
| `entries` | explain | names of the entries to which a condition applies |
| `entry` | report | name of the entry to which a warning applies |
| `error` | report | text of the error of an event |
| `event` | parameter, report | created event. As a parameter, the id of an event to explain |
| `events` | diff, explain, report, rule file | events of a rule, a condition or a result. In a warning, the number of events |
| `exceptions` | explain, rule file | results that are excluded by entity, value or period |
| `excluded` | diff, report | results that an exception excludes |
| `expected` | explain | values that a condition requires |
| `explain` | command, path | explains why rules match or do not match |
| `explanations` | explain | list of explained rules |
| `fail_on_skipped_rules` | option | returns a separate exit status if a rule is skipped |
| `failed` | explain | the condition is not satisfied |
| `field` | explain, report | entity, kind, tag, group or value of an event |
| `first_event` | report | first event to which a warning applies |
| `first_match` | explain, rule file | ordered list of rules, of which only the first match has a result |
| `found` | explain | actual values for a condition |
| `from` | explain, report, rule file, topology file | start of a time limit, a relation, a link or a period. In a result, the matched events by entry |
| `function` | explain, rule file | relation that the application registers |
| `given` | explain | condition: the entries select all given events |
| `group` | explain, rule file | field: a group of the entity |
| `groups` | topology file | groups of entities |
| `gt` | rule file | greater than |
| `gte` | explain, rule file | greater than or equal to |
| `healthz` | path | the process is running |
| `help` | option, service option | prints the options |
| `hops` | explain, rule file | largest number of links between two entities |
| `html` | option | file for the report |
| `id` | diff, event file, report, rule file | id of a rule, an event or a cause |
| `ignore` | rule file | values that do not connect events |
| `ignored` | explain, report | values that `ignore` has excluded |
| `impact` | command | prints the entities that a failure of the given entities affects |
| `impacts` | report | entities that the failure of a cause affects. The command `impact` uses the same key |
| `incidents` | diff, report | events with a common cause |
| `invalid_events` | report | errors of the events that `skip_invalid` excluded |
| `json` | option | prints JSON |
| `keep` | rule file | values that the created event takes from its entry |
| `kind` | diff, event file, explain, report, rule file | type of an event. In a warning, the type of the warning |
| `kinds` | explain, rule file | kinds that an entry selects |
| `line` | error | line of an error |
| `link` | explain | kind of a link in a relation |
| `linked` | explain, rule file | relation: links connect the entities |
| `links` | diff, report, topology file | connections between entities. In an incident, the connections from causes to events |
| `listen` | service option | address and port |
| `lost` | report | entities without a connection to an origin |
| `lt` | rule file | less than |
| `lte` | rule file | less than or equal to |
| `matches` | explain | `true` if a rule matches |
| `max` | rule file | longest time of a time limit |
| `max_body_bytes` | service option | largest request |
| `max_comparisons` | option, parameter, report, service option | largest number of comparisons between events for a rule |
| `max_listed_events` | rule file | largest number of events of an entry that a result lists |
| `max_ms` | explain | `max` in milliseconds |
| `max_requests` | service option | largest number of simultaneous evaluations |
| `median` | explain | median of the members of a group |
| `members` | explain | members of a group that `peers` compares |
| `message` | error | text of an error |
| `meta` | rule file | information about a rule file |
| `min` | rule file | shortest time of a time limit |
| `min_ms` | explain | `min` in milliseconds |
| `min_percent` | explain, rule file | smallest percentage of the related entities that have an event |
| `missing` | explain | entities without a path to the other entity of a relation |
| `missing_events` | diff | the current report does not contain the events |
| `missing_field` | report | warning: no event has the field |
| `mixed_types` | report | warning: a field has numbers and texts |
| `multiple_matches` | report | warning: several rules of `unique_match` match the same event |
| `name` | explain, rule file | name of a rule file or of a function |
| `not_evaluated` | explain | a previous condition failed |
| `not_matched` | diff | the events no longer satisfy the rule |
| `not_selected` | explain | given events that no entry selects |
| `of` | explain, rule file | entries of a relation, or the entry of a value |
| `once` | explain, rule file | each event of an entry is part of at most one match of the rule |
| `origins` | topology file | entities from which reachability is evaluated |
| `owner` | rule file | owner of a rule file |
| `parts` | diff | names of the parts with a difference |
| `peers` | rule file | comparison of a value with the other members of a group |
| `pending` | report | matches that are not decided yet |
| `prefer_largest` | report, rule file | value that decides between equal causes. In the report, the numbers that were compared |
| `previous` | diff | report of the previous evaluation, or the id of a result in it |
| `provisional` | report, rule file | results before their decision |
| `ratio` | explain, rule file | limit for the ratio between a value and the median |
| `readyz` | path | the rules have been read |
| `reason` | diff, explain, report, rule file | reason of an exception |
| `rejected` | explain | events for which a registered function returned `false` |
| `relate` | rule file | relations of a rule |
| `reload` | service option | interval at which files are read again |
| `removed` | diff | previous results without a current result |
| `required_comparisons` | report | minimum for the number of comparisons that a skipped rule requires |
| `rerouted` | report | entities that remain connected through another path |
| `result` | explain, option, parameter | id of a created or provisional result |
| `results` | diff | created and provisional events |
| `rule` | error, explain, option, parameter, report | id of a rule |
| `rules` | option, report, rule file, service option | list of rules, or the path of the rule files |
| `run` | command, path | applies rules to events |
| `same` | explain, rule file | relation: the events have the same value of a field |
| `satisfied` | explain | the condition is satisfied |
| `settings` | option, report, rule file, service option | named values for the limits of rules, or the path of the file that replaces them |
| `shared` | explain, rule file | relation: the events have at least one value of a field in common |
| `silent` | explain, option, parameter, rule file | cause without an event |
| `skip_invalid` | option, parameter | excludes invalid events |
| `skipped` | diff, explain, report | rules without a result because of `max_comparisons` |
| `skipped_rules` | report | skipped rules on which a skipped rule depends |
| `source` | event file, explain | system that reported an event |
| `span` | rule file | time within which the counted events occur |
| `state` | explain | whether a condition is satisfied |
| `sum` | explain, rule file | minimum of a sum, its actual value, or relation: comparison of the sum of several events with a number of another event |
| `tag` | rule file | tag that an entry selects |
| `tags` | event file, explain, rule file | tags of an event |
| `test` | command | compares the result with an expected result |
| `text` | explain | condition as a sentence |
| `text_value` | report | warning: a value is a text instead of a number |
| `tied` | diff, report | number of causes with the highest rank |
| `time` | explain, rule file | time limits of a rule |
| `timeout` | service option | time limit of a request |
| `to` | explain, rule file, topology file | end of a time limit, a relation or a link |
| `tolerance` | rule file | accepted difference of two numbers, in the unit of the values |
| `tolerance_percent` | rule file | accepted difference of two numbers, as a percentage of the second number |
| `topology` | option, service option | path of the topology file, or of the directory with topology files |
| `total` | explain | number of all related entities |
| `type` | diff, explain, rule file | type of a rule file, of a condition or of a removal |
| `unchanged` | diff | continued results without a difference |
| `undirected` | topology file | kinds of links that apply in both directions |
| `unexplained` | explain, report | events that are not part of a result |
| `unique_match` | rule file | list of rules, of which at most one is expected to match an event |
| `unknown_entity` | report | warning: the topology does not contain the entity |
| `until` | diff, explain, report, rule file | time of a decision, or the end of a period |
| `used` | diff, report | `true` if another rule uses the created event |
| `valid` | explain, rule file | period of a rule or of an exception |
| `value` | explain, report, rule file | numeric limit, the field with a value of an event, or relation: comparison of the numbers of two events |
| `values` | diff, event file, explain, report, rule file | named values of an event |
| `version` | diff, explain, option, report, rule file, service option | version of a rule, or of the program |
| `warning` | report | text of a warning |
| `warnings` | report | possible errors in the rules, the topology or the events |
| `weight` | report, rule file | how much an event counts for the selection of a cause. In the report, the total of a cause or of an incident |
| `weights` | rule file | list of kinds with their weight |
| `within` | rule file | time within which the members of a group are compared |
| `within_ms` | explain | time for counted events in milliseconds |

## Types

The [documentation of the library](https://docs.rs/chainette) describes the public types:

`Cause`, `Changed`, `ChangedPart`, `Condition`, `ConditionState`, `ConditionType`,
`ConditionValue`, `Correlator`, `Count`, `Diff`, `DiffError`, `Differences`, `Disabled`, `Errors`,
`Event`, `EventError`, `EventFile`, `EventFileError`, `EventFileProblem`, `EventSum`,
`EventValue`, `Exception`, `Excluded`, `ExplainError`, `Explainer`, `Explanation`, `Field`, `FileError`, `FileProblem`,
`Finding`, `Functions`, `IgnoredValue`, `Impact`, `Incident`, `Limit`, `Link`, `LinkEnd`,
`Number`, `Operator`, `Outcome`, `Pattern`, `Peers`, `Pending`,
`Preference`, `Provisional`, `Quantity`, `Relation`,
`RemovalReason`, `Removed`, `Report`, `ReportFile`, `Rule`, `RuleError`, `RuleFile`,
`RuleProblem`, `RuleSet`, `RuleSetBuilder`, `Setting`, `Settings`, `SkipReason`, `Skipped`, `TimeLimit`,
`TimeSpan`, `Timestamp`, `TimestampError`, `Tolerance`, `Topology`, `TopologyBuilder`, `TopologyError`,
`Value`, `Warning`, `WarningKind`, `Weight`

## Planned names

These names are defined in open issues and are also reserved:

| Name | Place | Issue |
|---|---|---|
| `threads` | option, service option | [Evaluate independent rules at the same time](https://github.com/CharmingGroot/chainette/issues/137) |
