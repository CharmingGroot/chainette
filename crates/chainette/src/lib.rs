//! Event correlation with rules and a predefined topology of entities.
//!
//! A [`RuleSet`] contains the rules, and a [`Topology`] contains the entities,
//! their links and their groups. A [`Correlator`] applies the rules to
//! classified events and returns a [`Report`].
//!
//! With the feature `yaml`, rules and topologies can be read from YAML files.
//! The [reference] describes the file format.
//!
//! [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod correlate;
mod errors;
mod event;
#[cfg(feature = "yaml")]
mod file;
mod matching;
mod report;
mod rules;
mod topology;

pub use correlate::{Correlator, EventError};
pub use errors::Errors;
pub use event::{Event, Number, TimeSpan, Timestamp, Value};
#[cfg(feature = "yaml")]
pub use file::{FileError, FileProblem};
pub use report::{Finding, IgnoredValue, Report};
pub use rules::{
    Count, Field, Limit, Outcome, Pattern, Quantity, Relation, Rule, RuleError, RuleProblem,
    RuleSet, RuleSetBuilder, TimeLimit,
};
pub use topology::{Topology, TopologyBuilder, TopologyError};
