# Changelog

All crates of the workspace share one version. Each release lists its changes
per crate, with the issue or pull request that contains the details.

## Compatibility

chainette is at version 0.x.

- A minor release (0.1 to 0.2) may change the public Rust API, the format of rule
  files, topology files and event files, and the output of the `chainette`
  command. Each such change is listed under "Changed" or "Removed".
- A patch release (0.1.0 to 0.1.1) changes none of them. It fixes defects and
  updates dependencies.
- The minimum supported Rust version, 1.89, is raised only in a minor release.

## Unreleased

## 0.10.0 (2027-01-01)

### Added

- `chainette`: `Correlator::with_threads` evaluates rules that do not use the events of each other at
  the same time. The default is one thread. The number of threads has no effect on the result
  (#137)
- `chainette-cli`: the option `--threads` sets the number of threads for `run`, `test` and `explain`. The
  default is the number of processors (#137)
- `chainette-server`: the option `--threads` sets the number of threads for each request. The default is 1
  (#137)

### Changed

- `chainette`: events require about half of the memory. The clones of an `Event` share their content,
  the values are stored in a sorted list, and the events of an `EventFile` share the names of their
  values and their kinds. All results are unchanged (#135)
- `chainette`: `Event::values` returns an iterator over the names and the values in the order of the
  names. Previously, it returned a reference to a `BTreeMap` (#135)
- `chainette`: the evaluation of many rules requires less than half of the time. Equal values of
  different events have the same number, which all rules use. Previously, each rule compared the texts
  of its events again. The numbers require additional memory. All results are unchanged (#136)
- `chainette`: rules with an absent event or with a compared sum select their events once in place of
  twice, and the rules of a group are found without a search through all rules. All results are
  unchanged (#138)

## 0.9.0 (2027-01-01)

### Added

- `chainette`: the relation `{ sum: amount, of: shipment, lt: { value: amount, of: bill } }` in rule
  files, and `EventSum` and `Relation::Sum`, compare the sum of several events with a number of
  another event. The comparison is decided when the time limits have passed. `explain` shows the
  sum and the number (#127)
- `chainette`: `tolerance` and `tolerance_percent` in rule files, and `Tolerance` with
  `gt_with_tolerance` and `lt_with_tolerance`, accept a small difference in the relations that
  compare two values or a sum with a value. `explain` contains the tolerance (#128)
- `docs/INDEX.md` lists all operations of the rule files, the topology files and the command with an
  example, the first version and a link to the details. The plugin for agents reads this index
  first, and then only the required sections (#130)

### Changed

- `chainette`: a rule with three or more entries requires fewer comparisons, because at each step the
  entry with the fewest events to compare is next. Previously, one order applied to all events,
  and an entry with only a time limit could precede an entry with a common value. Rules that
  were skipped can now be below the limit for comparisons. All other results are unchanged (#134)
- `chainette`: `Relation::Value` has the field `tolerance` and is non-exhaustive. Code that creates it
  directly requires the methods of `EventValue`, and a pattern for it requires `..` (#128)

## 0.8.0 (2026-12-31)

### Added

- `chainette`: `max_listed_events` in rule files and `Pattern::max_listed_events` limit the number of
  events of an entry that a result lists. `count` in the JSON output and `count()` of each result
  contain the number of all events. For an entry with `count: { gte: n }`, the time, the memory and
  the number of comparisons no longer grow with the square of the number of events of one
  entity (#116)
- `chainette-cli`: `run`, `explain` and the HTML report show the number of all events (#116)

### Changed

- `chainette`: an entry of a rule only reads the events of its kinds, or of its tags if it has no
  kind. Rules that select no events require almost no time. The results are unchanged (#117)
- `chainette`: the time for reading rules no longer grows with the square of the number of rules. The
  order of the rules is unchanged (#120)
- `chainette`: the selection of causes requires less time and memory if a cause explains many created
  events. The results are unchanged (#116)

### Fixed

- `chainette-server`: the message that a rule set was replaced is printed after the replacement.
  Previously, a request that followed the message immediately could still use the previous rules
  (#121)

## 0.7.0 (2026-12-31)

### Added

- `chainette`: `prefer_largest` in rule files and `Rule::prefer_largest` decide between equal causes
  by a value of their events. `Incident::prefer_largest` and the key `prefer_largest` of the
  JSON output contain the compared numbers (#104)
- `chainette-cli`: `run` and the HTML report show the value that selected the cause (#104)
- `chainette`: `min_percent` in a relation and `Rule::relate_min_percent` require a minimum
  percentage of the linked entities or of the members of a group. The explanation contains the
  number of entities as `ConditionType::MinPercent` (#106)
- `chainette`: `weights` in rule files and `RuleSetBuilder::weight` define how much the events of a
  kind count for the selection of a cause, as a fixed number or by a value of the event. The
  incidents are then sorted by weight. `Incident::weight`, `Cause::weight` and the keys `weight` of
  the JSON output contain the totals (#108)
- `chainette-cli`: `run` and the HTML report show the weights (#108)

## 0.6.0 (2026-12-30)

### Added

- `chainette`: the relation `value` in rule files and `EventValue` compare the numbers of two
  events with `gt`, `gte`, `lt` or `lte`. `explain` contains both numbers (#86)
- `chainette-cli`: `chainette impact` prints the entities that a failure of a given entity affects,
  with the topology only (#57)

## 0.5.0 (2026-12-30)

### Added

- `chainette`: `first_match` in rule files and `RuleSetBuilder::first_match` define an ordered
  list of rules. For each event, only the first matching rule has a result. `explain` names the
  previous rule with a result (#53)
- `chainette`: the relation `shared` in rule files and `Relation::shared` require at least one
  common group, tag or value. An entity in several groups has one result with the events of all
  groups, and an entity without a group has no other members for `count: 0` (#54)
- `chainette`: `exceptions` in rule files and `RuleSetBuilder::exception` exclude results by
  entity, value or period. `Report::excluded` and the key `excluded` of the JSON output list the
  excluded results with the reason, and `explain` names the exception (#61)
- `chainette-cli`: `run` and the HTML report list the excluded results, and `check` prints the
  number of exceptions (#61)
- `chainette`: `provisional: true` in rule files and `Rule::provisional` list a result before a
  later event can no longer prevent it. `Report::provisional` and the key `provisional` of the
  JSON output also contain matches that only wait for previous rules in `first_match` (#66)
- `chainette-cli`: `run` and the HTML report list the provisional results (#66)
- `chainette`: `Condition::condition_type`, `Condition::patterns`, `Condition::expected_values`
  and `Condition::found_values` return the content of a condition as values. The feature `serde`
  implements `Serialize` for `Explanation` (#68)
- `chainette`: `Explainer::explain_result` explains a created or provisional result with the
  events of this result (#68)
- `chainette-cli`: the options `--json` and `--result` of `explain` (#68)
- `chainette`: with the feature `json`, `EventFile` reads events in JSON Lines format, returns
  the lines without an event and assigns the errors of events to their lines (#70)
- `chainette-server`: a new crate with an HTTP service that applies rules to events and explains
  the results. The responses are identical to the JSON output of the command. Changed rule files
  can be read while the service is running (#71)
- `chainette-cli`: a library with the parts that the command and the service have in common. It
  can change in any release (#71)
- `chainette`: `Diff` contains the differences between the reports of two evaluations. A result
  whose id has changed because of a late event is connected with its previous result, and each
  removed result has a reason. With the feature `serde`, `ReportFile` reads the JSON output of a
  report (#76)
- `chainette-cli`: the command `diff` (#76)
- `chainette-server`: the path `/v1/diff` (#76)
- `chainette`: `settings` in rule files define named values for the limits of rules, such as
  `max: $job_limit`. `Settings` and `RuleSet::from_yaml_files_with` replace the default values.
  `RuleSet::settings`, `Report::settings` and the key `settings` of the JSON output contain the
  applied values (#78)
- `chainette-cli`: the option `--settings`. `check`, `run` and the HTML report list the settings
  (#78)
- `chainette-server`: the option `--settings` (#78)
- `chainette`: `Skipped::required_comparisons` and the key `required_comparisons` of the JSON
  output contain a minimum for the number of comparisons that a skipped rule requires (#55)
- `chainette-cli`: the option `--fail-on-skipped-rules` of `run` and `explain` returns the exit
  status 4 if a rule is skipped (#55)
- `chainette`: `enabled: false` in rule files and `Rule::disabled` disable a rule. The other
  rules are evaluated as if the rule set did not contain it. `RuleSet::disabled`,
  `Report::disabled`, `Explainer::disabled` and the key `disabled` of the JSON output list the
  disabled rules, and a `Diff` names them as the reason for a removed result (#62)
- `chainette`: `valid` in rule files, `Rule::valid_from` and `Rule::valid_until` limit a rule to
  the events of a period. `explain` contains the period as a condition (#62)
- `chainette-cli`: `check`, `run`, `explain` and the HTML report list the disabled rules (#62)
- `chainette`: `once: true` for an entry in rule files and `Pattern::once` use each event of the
  entry for at most one match of the rule. `explain` names the match that already contains the
  event (#63)
- `chainette`: `unique_match` in rule files and `RuleSetBuilder::unique_match` define a list of
  rules of which at most one is expected to match an event. If several rules match, the report
  contains a warning with their ids. The warnings of the JSON output have the new key `rules`
  (#64)
- `chainette`: `Topology::from_yaml_files` reads a topology from several texts (#56)
- `chainette-cli`, `chainette-server`: the option `--topology` accepts a directory (#56)

### Changed

- `chainette`: a rule compares only events with the same value or with related entities, if
  the rule contains `same`, `linked` or `cut_off`. The number of comparisons decreases with
  the number of different values, and a rule that was skipped can now have results. The
  results of all other rules are unchanged (#52)
- `chainette-cli`: the text output of `run` and `explain` starts with the skipped rules. In the
  output of `run`, the warnings follow (#55)

### Fixed

- `chainette`: if a rule does not match, `explain` listed only the given events for the
  satisfied conditions before the failed one, such as `at least 3 events: 1 events`. Counts and
  sums now include all events of the combination, and entries without a given event list their
  events (#68)
- `chainette`: topology files with more than 62,499 links and rule files with more than
  approximately 5,800 rules were rejected. The limit depended on the version of the YAML parser.
  A file can now contain up to 2,000,000 keys and values, which corresponds to approximately
  500,000 links, and the error for a larger file describes the limit (#56)

## 0.4.0 (2026-12-28)

### Added

- `chainette`: `Timestamp` can be created from `SystemTime`, and a `TimeSpan` can be
  added to a `Timestamp` or subtracted from it (#45)
- `chainette`: the feature `serde` implements `Serialize` for `Report` and its parts, with
  the keys of `chainette run --json` (#29)
- `chainette`: `Report::as_of` returns the time of the evaluation, and
  `Report::with_impacts` adds the impact of a failure for the selected causes (#29)
- `chainette`: `Timestamp` implements `Default` (#29)
- `chainette`: `Correlator::skip_invalid_events` excludes invalid events in place of an error
  for the complete input. `Report::invalid_events` and `Explainer::invalid_events` list the
  errors, and the JSON form has the key `invalid_events` (#28)
- `chainette`: `Report::warnings` lists conditions that events cannot satisfy because of
  their data or their entity: an entity that the topology does not contain, a text instead of
  a number, a value, tag or group that no event has, and the same value as a number and as a
  text. `chainette run` prints the warnings, and the JSON form has the key `warnings` (#49)
- `chainette-cli`: the option `--skip-invalid` of `run` and `explain` (#28)
- `chainette-cli`: the event file can start with a byte order mark (#28)

### Changed

- `chainette`: the id of a created event contains the ids of the events that identify the
  result, such as `paid-twice#p4`, in place of a number. Events that are not part of a
  result no longer change its id. The id of a cause without an event contains the first
  explained event, such as `device_down@switch-1#u3`. Expected results of `chainette test`
  that contain such ids must be updated (#26)
- `chainette`: `EventError::EmptyName` is replaced by `EmptyId`, `EmptyKind` and
  `EmptyEntity`, and `EventError::id` returns the id of the event (#28)
- `chainette-cli`: errors in events contain the line. At most 100 errors are printed (#28)
- `chainette`: errors in rule and topology files describe the expected value, such as
  "expected a whole number from 0 to 4294967295", in place of "invalid u32" (#50)
- `chainette`: `RuleProblem::EmptyName` contains the key and the entry of the empty name.
  `TopologyError::EmptyName` is replaced by `EmptyNameInLink` and `EmptyNameInGroup`, and
  the error for a link contains the line (#50)
- `chainette-cli`: `run`, `test` and `explain` print an error if the time of the evaluation is
  not given and the latest event is more than five minutes in the future (#50)

### Fixed

- `chainette-cli`: control characters in ids and other texts are printed in an escaped form.
  A line break in an id could add lines to the result (#50)
- `chainette-cli`: the package contains the license file (#51)

## 0.3.0 (2026-12-28)

### Added

- `chainette-cli`: `--rules` accepts a directory and reads the rule files of the directory and
  its subdirectories as one set of rules (#42).
- `chainette`: the optional key `meta` in a rule file, with `type`, `name`, `description` and
  `owner`. `chainette check` prints the metadata of each file (#42).
- `chainette`: `RuleSet::from_yaml_files` reads several texts with their paths, and
  `FileError::path` returns the path of the affected text (#42).
- `chainette`: `Outcome::at`, or the key `at` of `emit` in a rule file, sets the time of a
  created event to the time of an entry. `Finding::decided_at` returns the time at which
  the conditions were satisfied (#25).
- `chainette-cli`: the output of `run --json` contains `decided_at` for each created event
  (#25).
- `chainette`: `Relation::Different`, or the key `different` in a rule file, requires
  events with different values, for example at different entities of one group (#27).
- `chainette`: `Correlator::with_max_comparisons` sets a limit for the comparisons of
  each rule, and `Report::skipped` returns the rules without a result (#11).
- `chainette`: `Topology::impact_of` returns the entities that are affected by a failure of
  an entity: entities without a path to an origin, dependent entities and entities with
  another path. `TopologyBuilder::dependent`, or the key `dependent` in a topology file,
  defines which entity of a link depends on the other one. `Correlator::topology` returns
  the topology (#11).
- `chainette-cli`: `run` prints the impact for the selected causes, with the key `impacts`
  in the output of `--json` (#11).
- `chainette-cli`: `run --html <file>` writes the result to one HTML file with drawings of the
  incidents (#39).
- `chainette`: `Topology::links` and `Topology::origins` return the links and the origins of
  a topology (#39).
- Plugin for Claude Code in `plugins/chainette`, with instructions for writing, validating
  and testing rules (#35).
- `chainette-cli`: the option `--max-comparisons`, and the key `skipped` in the output of
  `run --json` (#11).

### Changed

- `chainette`: the key `rules` is optional in a rule file. A rule set that is read from files
  without any rule is an error, which includes `rules: []` (#42).
- `chainette`: an event created from a `count` or a `sum` has the time at which the limit was
  reached. In 0.2.0, further events within the time span moved it to the time of the last
  event. Rules that use the created event can produce other results (#25).
- `chainette`: `Outcome::Emit` contains the field `at` (#25).
- `chainette`: a rule that requires more than 1,000,000 comparisons is skipped by
  default, together with the rules that use its events (#11).
- `chainette-cli`: `test` fails if a rule is skipped, unless the expected result
  contains the key `skipped` (#11).
- `chainette`: the selection of causes requires less time if many events explain each
  other or if there are many incidents (#11). The results do not change.
- `chainette`: the comparison with the median of a group (`peers`) requires less time for
  large groups (#11). The results do not change.

### Fixed

- `chainette`: a rule produces one result for each matching event of an entry
  without `count`, also if the results contain the same events. Two restarts that
  a rule compares with other restarts create two events instead of one (#24).

## 0.2.0 (2026-12-27)

### Added

- `chainette`: `peers` in the limits of a value compares the value with the median
  of the other members of a group (#20).
- `chainette`: `Report::pending` returns the matches that a later event can still
  prevent or change, with the time of the decision (#21).
- `chainette`: `Functions` contains conditions implemented in Rust. A rule refers
  to a function with `Relation::Function`, or with the key `function` in a rule
  file that is read with `RuleSet::from_yaml_with` (#22).
- `chainette`: `Value::as_number` and `Value::as_text` (#22).
- `chainette-cli`: `run` prints pending rules, and `run --json` has the key
  `pending` (#21).

### Changed

- `chainette`: `RuleSet`, `RuleSetBuilder`, `Correlator` and `Explainer` no longer
  implement `UnwindSafe` and `RefUnwindSafe`, because they can contain functions
  (#22).

## 0.1.0 (2026-12-25)

### Added

- `chainette`: `Correlator` applies rules to events and returns a report. Rules
  create events with `emit` (#13), or link a cause to its effects with `cause`.
  Linked events form incidents with ranked causes, which can be entities without
  an event (#14).
- `chainette`: `Explainer` reports the first failed condition of a rule for given
  events (#15).
- `chainette`: `sum` requires the sum of a value within a time span (#16).
- `chainette-cli`: new crate with the command `chainette`, which provides `check`,
  `run`, `test` and `explain` (#15).

### Changed

- `chainette`: `Count` and `Quantity` no longer implement `Eq` (#16).

## 0.0.1 (2026-12-25)

Registers the crate name `chainette`. The version validates rules and topologies
(#1) and reads them from YAML with the feature `yaml` (#2), but does not apply
rules to events.
