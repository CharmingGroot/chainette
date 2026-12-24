//! Correlates classified events into incidents and ranks their likely root
//! causes, using rules and a predefined topology of entities.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod errors;
mod event;
mod rules;
mod topology;

pub use errors::Errors;
pub use event::{Event, Number, TimeSpan, Timestamp, Value};
pub use rules::{
    Count, Field, Limit, Outcome, Pattern, Quantity, Relation, Rule, RuleError, RuleProblem,
    RuleSet, RuleSetBuilder, TimeLimit,
};
pub use topology::{Topology, TopologyBuilder, TopologyError};
