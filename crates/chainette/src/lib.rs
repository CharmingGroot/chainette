//! Event correlation with rules and a predefined topology of entities.
//!
//! A [`RuleSet`] contains the rules, and a [`Topology`] contains the entities,
//! their links and their groups. A [`Correlator`] applies the rules to
//! classified events and returns a [`Report`] with incidents, their causes and the
//! events created by rules. An [`Explainer`] evaluates the conditions of a rule for
//! given events. A [`Diff`] contains the differences between the reports of two evaluations.
//!
//! With the feature `yaml`, rules and topologies can be read from YAML files.
//! The [reference] describes the file format. With the feature `json`, events can be read from
//! texts in JSON Lines format. With the feature `serde`, a [`Report`], an [`Explanation`],
//! a [`Diff`] and their parts implement `Serialize`.
//!
//! [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(all(doctest, feature = "serde", feature = "yaml"))]
#[doc = include_str!("../../../README.md")]
struct Readme;

mod budget;
mod causes;
mod correlate;
mod delay;
mod diff;
mod errors;
mod event;
#[cfg(feature = "json")]
mod event_file;
mod explain;
#[cfg(feature = "yaml")]
mod file;
mod ids;
mod impact;
mod indexed;
#[cfg(feature = "serde")]
mod json;
mod matched;
mod matching;
mod once;
mod report;
mod rules;
mod select;
mod threads;
mod topology;
mod warnings;

pub use correlate::Correlator;
pub use diff::{
    Changed, ChangedPart, Diff, DiffError, Differences, RemovalReason, Removed, ReportFile,
};
pub use errors::Errors;
pub use event::{Event, EventError, Number, TimeSpan, Timestamp, TimestampError, Value};
#[cfg(feature = "json")]
pub use event_file::{EventFile, EventFileError, EventFileProblem};
pub use explain::{
    Condition, ConditionState, ConditionType, ConditionValue, ExplainError, Explainer, Explanation,
};
#[cfg(feature = "yaml")]
pub use file::{FileError, FileProblem, RuleFile, Settings};
pub use impact::Impact;
pub use report::{
    Cause, Disabled, Excluded, Finding, IgnoredValue, Incident, Link, Pending, Preference,
    Provisional, Report, SkipReason, Skipped, Warning, WarningKind,
};
pub use rules::{
    Count, EventSum, EventValue, Exception, Field, Functions, Limit, Operator, Outcome, Pattern,
    Peers, Quantity, Relation, Rule, RuleError, RuleProblem, RuleSet, RuleSetBuilder, Setting,
    TimeLimit, Tolerance, Weight,
};
pub use topology::{LinkEnd, Topology, TopologyBuilder, TopologyError};
