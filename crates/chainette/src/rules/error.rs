use std::error::Error;
use std::fmt;

use super::Rule;

/// A problem in one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    rule: String,
    problem: RuleProblem,
}

impl RuleError {
    pub(super) fn new(rule: &Rule, problem: RuleProblem) -> Self {
        Self {
            rule: rule.id.clone(),
            problem,
        }
    }

    /// The id of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// What is wrong.
    pub fn problem(&self) -> &RuleProblem {
        &self.problem
    }
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rule `{}`: {}", self.rule, self.problem)
    }
}

impl Error for RuleError {}

/// What is wrong with a rule. A text field holds the name in question.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleProblem {
    /// The rule id, or a name, type, tag or value in the rule, is empty.
    EmptyName,
    /// Another rule has the same id.
    DuplicateId,
    /// Rules use each other's events in a circle. The ids are in order.
    Cycle(Vec<String>),
    /// The rule has no event that has to occur.
    NoEvent,
    /// Two events of the rule have the same name.
    DuplicateEvent(String),
    /// An event is given neither a type nor a tag.
    NoKindOrTag(String),
    /// A relation, a time limit or the result refers to an event that the rule
    /// does not have.
    UnknownEvent(String),
    /// A relation or time limit compares an event with itself.
    SameEvent(String),
    /// A relation names no event.
    EmptyRelation,
    /// A relation or time limit has no single event to compare with.
    NoSingleEvent(String),
    /// A link relation allows no link.
    ZeroHops(String),
    /// No time limit connects an event to the rest of the rule.
    NoTimeLimit(String),
    /// The least time of a limit is longer than the most.
    ReversedTime {
        /// The start of the time limit.
        from: String,
        /// The end of the time limit.
        to: String,
    },
    /// A count of zero, which is written as the absence of the event.
    ZeroCount(String),
    /// A time for a count is not positive.
    EmptySpan(String),
    /// Several events without a single one have no time for the count.
    NoSpan(String),
    /// A limit has no bound, a bound that is not finite, or bounds that no
    /// number meets.
    ImpossibleLimit {
        /// The event with the limit.
        event: String,
        /// The value the limit is on.
        value: String,
    },
    /// The cause is not a single event.
    CauseNotSingle(String),
    /// A cause has no event to explain.
    NoEffect(String),
    /// The created event takes its entity from an absent event.
    AbsentEntity(String),
    /// A silent event is not the cause of the rule.
    SilentNotCause(String),
    /// A silent event needs exactly one type and no tag or limit.
    SilentKind(String),
    /// A silent event has no link relation, so its entities are unknown.
    SilentWithoutLink(String),
    /// The topology has no link of this kind.
    UnknownLinkKind(String),
    /// No origin has a path over links of this kind.
    NoPaths(String),
    /// The topology has no group of this kind.
    UnknownGroupKind(String),
}

impl fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("a name is empty"),
            Self::DuplicateId => f.write_str("another rule has the same id"),
            Self::Cycle(ids) => {
                f.write_str("rules use each other's events in a circle: ")?;
                for id in ids {
                    write!(f, "`{id}` uses ")?;
                }
                match ids.first() {
                    Some(first) => write!(f, "`{first}`"),
                    None => Ok(()),
                }
            }
            Self::NoEvent => f.write_str("no event has to occur"),
            Self::DuplicateEvent(name) => write!(f, "two events are named `{name}`"),
            Self::NoKindOrTag(name) => write!(f, "event `{name}` has neither a kind nor a tag"),
            Self::UnknownEvent(name) => write!(f, "no event is named `{name}`"),
            Self::SameEvent(name) => write!(f, "event `{name}` is compared with itself"),
            Self::EmptyRelation => f.write_str("a relation names no event"),
            Self::NoSingleEvent(name) => write!(
                f,
                "event `{name}` is not compared with a single event; one side has to be one"
            ),
            Self::ZeroHops(kind) => write!(f, "the relation over `{kind}` allows no link"),
            Self::NoTimeLimit(name) => {
                write!(f, "no time limit connects event `{name}` to the others")
            }
            Self::ReversedTime { from, to } => write!(
                f,
                "the time from `{from}` to `{to}` has a minimum above its maximum"
            ),
            Self::ZeroCount(name) => write!(
                f,
                "event `{name}` has a count of zero; state its absence instead"
            ),
            Self::EmptySpan(name) => write!(f, "the time to count event `{name}` is not positive"),
            Self::NoSpan(name) => write!(f, "event `{name}` needs a time to count in"),
            Self::ImpossibleLimit { event, value } => {
                write!(
                    f,
                    "no number meets the limit on `{value}` of event `{event}`"
                )
            }
            Self::CauseNotSingle(name) => write!(f, "the cause `{name}` is not a single event"),
            Self::NoEffect(name) => write!(f, "the cause `{name}` has no event to explain"),
            Self::AbsentEntity(name) => {
                write!(f, "event `{name}` is absent and gives no entity")
            }
            Self::SilentNotCause(name) => {
                write!(f, "event `{name}` may be silent only as the cause")
            }
            Self::SilentKind(name) => write!(
                f,
                "event `{name}` may be silent, so it takes one kind and no tag or limit"
            ),
            Self::SilentWithoutLink(name) => write!(
                f,
                "event `{name}` may be silent, but no link relation tells at which entities"
            ),
            Self::UnknownLinkKind(kind) => write!(f, "the topology has no `{kind}` link"),
            Self::NoPaths(kind) => write!(f, "no origin has a path over `{kind}` links"),
            Self::UnknownGroupKind(kind) => write!(f, "the topology has no `{kind}` group"),
        }
    }
}
