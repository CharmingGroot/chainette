use std::error::Error;
use std::fmt;

use super::{Field, Operator, Rule, Tolerance};

/// An error in a rule or in the settings of a rule set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    rule: Option<String>,
    problem: RuleProblem,
}

impl RuleError {
    pub(super) fn new(rule: &Rule, problem: RuleProblem) -> Self {
        Self {
            rule: Some(rule.id.clone()),
            problem,
        }
    }

    #[cfg(feature = "yaml")]
    pub(crate) fn duplicate(id: String) -> Self {
        Self {
            rule: Some(id),
            problem: RuleProblem::DuplicateId,
        }
    }

    pub(super) fn of_all(problem: RuleProblem) -> Self {
        Self {
            rule: None,
            problem,
        }
    }

    /// Returns the id of the rule, or `None` if the error is not specific to a
    /// rule.
    pub fn rule(&self) -> Option<&str> {
        self.rule.as_deref()
    }

    /// Returns the problem.
    pub fn problem(&self) -> &RuleProblem {
        &self.problem
    }
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(rule) = &self.rule {
            write!(f, "rule `{rule}`: ")?;
        }
        write!(f, "{}", self.problem)
    }
}

impl Error for RuleError {}

/// The problem described by a [`RuleError`]. Text fields contain the affected
/// name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleProblem {
    /// A name in the rule is empty.
    EmptyName {
        /// The key of the name in a rule file, such as `id`, `kind` or `linked`.
        key: &'static str,
        /// The pattern that contains the name.
        event: Option<String>,
    },
    /// Another rule has the same id.
    DuplicateId,
    /// Rules depend on each other in a cycle. The variant contains the ids in
    /// the order of dependency.
    Cycle(Vec<String>),
    /// The rule contains only absent events.
    NoEvent,
    /// Two patterns of the rule have the same name.
    DuplicateEvent(String),
    /// A pattern has neither a kind nor a tag.
    NoKindOrTag(String),
    /// A relation, a time limit or the outcome refers to an undefined pattern.
    UnknownEvent(String),
    /// A relation or a time limit compares a pattern with itself.
    SameEvent(String),
    /// A relation does not refer to a pattern.
    EmptyRelation,
    /// A relation or a time limit does not refer to a pattern with a single
    /// event.
    NoSingleEvent(String),
    /// [`Relation::Different`](crate::Relation::Different) refers to only one
    /// pattern.
    DifferentAlone(String),
    /// [`Relation::Different`](crate::Relation::Different) refers to more than one
    /// pattern with a count or an absent event.
    DifferentCounts(Field),
    /// [`Relation::Shared`](crate::Relation::Shared) refers to only one pattern.
    SharedAlone(String),
    /// [`Relation::Shared`](crate::Relation::Shared) refers to more than one pattern with
    /// a count or an absent event.
    SharedCounts(Field),
    /// The maximum number of links in a relation is zero.
    ZeroHops(String),
    /// The percentage in [`Rule::relate_min_percent`](crate::Rule::relate_min_percent) is not
    /// between 1 and 100.
    InvalidMinPercent(u32),
    /// [`Rule::relate_min_percent`](crate::Rule::relate_min_percent) refers to a relation other
    /// than [`Relation::Linked`](crate::Relation::Linked) and
    /// [`Relation::Same`](crate::Relation::Same) with a group.
    MinPercentRelation,
    /// The relation in [`Rule::relate_min_percent`](crate::Rule::relate_min_percent) does not
    /// refer to exactly one pattern with a count.
    MinPercentCount,
    /// A pattern is not connected to the other patterns by time limits.
    NoTimeLimit(String),
    /// The minimum of a time limit exceeds the maximum.
    ReversedTime {
        /// The pattern at the start of the time limit.
        from: String,
        /// The pattern at the end of the time limit.
        to: String,
    },
    /// A pattern with [`Pattern::once`](crate::Pattern::once) does not select a single event.
    OnceNotSingle(String),
    /// A pattern has [`Pattern::once`](crate::Pattern::once), and the cause of the rule can be an
    /// entity without an event.
    OnceWithSilent(String),
    /// The period of the rule ends at or before its start.
    ReversedPeriod,
    /// The minimum count is zero. Use [`Pattern::none`](crate::Pattern::none) for
    /// an absent event.
    ZeroCount(String),
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) is zero.
    ZeroListedEvents(String),
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) is set for a pattern
    /// without a count.
    ListedEventsWithoutCount(String),
    /// [`Pattern::max_listed_events`](crate::Pattern::max_listed_events) is set in a rule with
    /// [`Outcome::Cause`](crate::Outcome::Cause).
    ListedEventsWithCause(String),
    /// The minimum of a sum is not a positive number.
    InvalidSum {
        /// The pattern with the sum.
        event: String,
        /// The name of the value.
        value: String,
    },
    /// [`Relation::Sum`](crate::Relation::Sum) refers to a pattern without a count for its sum.
    SumWithoutCount(String),
    /// [`Relation::Sum`](crate::Relation::Sum) refers to a pattern that has a count with a time
    /// span.
    SumWithSpan(String),
    /// A [`Tolerance`] is used with [`Operator::Gte`] or [`Operator::Lte`].
    ToleranceOperator(Operator),
    /// A [`Tolerance`] is negative.
    NegativeTolerance(Tolerance),
    /// The time span of a count is not positive.
    EmptySpan(String),
    /// A count or a sum requires a time span because the rule has no other pattern.
    NoSpan(String),
    /// A numeric limit has no bounds, infinite bounds or contradictory bounds.
    ImpossibleLimit {
        /// The pattern with the limit.
        event: String,
        /// The name of the value.
        value: String,
    },
    /// A comparison with the members of a group has a number of members or a time
    /// span that is not positive, or an invalid ratio.
    InvalidPeers {
        /// The pattern with the comparison.
        event: String,
        /// The name of the value.
        value: String,
    },
    /// The cause is not a pattern with a single event.
    CauseNotSingle(String),
    /// The rule contains no event besides the cause.
    NoEffect(String),
    /// The created event refers to an absent event for its entity.
    AbsentEntity(String),
    /// The created event refers to a pattern with a count for its time.
    TimeNotSingle(String),
    /// A rule in [`RuleSetBuilder::first_match`](crate::RuleSetBuilder::first_match) or
    /// [`RuleSetBuilder::unique_match`](crate::RuleSetBuilder::unique_match) defines a cause.
    CauseInGroup,
    /// The created event of a rule in
    /// [`RuleSetBuilder::first_match`](crate::RuleSetBuilder::first_match) or
    /// [`RuleSetBuilder::unique_match`](crate::RuleSetBuilder::unique_match) refers to a
    /// pattern with a count for its entity.
    BaseNotSingle(String),
    /// A rule with [`Rule::provisional`](crate::Rule::provisional) defines a cause.
    ProvisionalCause,
    /// A rule with [`Rule::prefer_largest`](crate::Rule::prefer_largest) does not define a
    /// cause.
    PreferLargestWithoutCause,
    /// A pattern accepts entities without an event but is not the cause.
    SilentNotCause(String),
    /// A pattern that accepts entities without an event does not have exactly
    /// one kind, or has a tag or a limit.
    SilentKind(String),
    /// A pattern that accepts entities without an event has no link relation.
    SilentWithoutLink(String),
    /// No function has this name. Functions are set with
    /// [`RuleSetBuilder::functions`](crate::RuleSetBuilder::functions).
    UnknownFunction(String),
    /// A function refers to more than one pattern with a count or an absent event.
    SeveralCounts(String),
    /// A function refers to a pattern that accepts entities without an event.
    SilentInFunction {
        /// The name of the function.
        function: String,
        /// The pattern.
        event: String,
    },
    /// [`Relation::Value`](crate::Relation::Value) or [`Relation::Sum`](crate::Relation::Sum)
    /// refers to a pattern that accepts entities without an event.
    SilentInValue(String),
    /// The topology does not contain a link of this kind.
    UnknownLinkKind(String),
    /// No origin has an outgoing link of this kind.
    NoPaths(String),
    /// The topology does not contain a group of this kind.
    UnknownGroupKind(String),
    /// Values are excluded for a field that neither [`Relation::Same`](crate::Relation::Same)
    /// nor [`Relation::Shared`](crate::Relation::Shared) uses.
    UnusedIgnore(Field),
    /// A number is excluded for a field that contains only texts.
    IgnoredNumber(Field),
    /// The [`Weight`](crate::Weight) of this kind is not a number from 0 to 1,000,000, or the
    /// name of its value is empty.
    InvalidWeight(String),
    /// Several weights are defined for this kind.
    DuplicateWeight(String),
    /// A weight is defined for a kind that no rule selects.
    UnusedWeight(String),
    /// An [`Exception`](crate::Exception) has an empty reason.
    NoReason,
    /// The exception with this reason has neither an entity, a value nor a period.
    NoCondition(String),
    /// The period of the exception with this reason ends at or before its start.
    EmptyPeriod(String),
    /// An exception refers to a rule that does not exist.
    UnknownRule(String),
}

impl fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName { key, event } => {
                write!(f, "a name in `{key}` ")?;
                if let Some(event) = event {
                    write!(f, "of event `{event}` ")?;
                }
                f.write_str("is empty")
            }
            Self::DuplicateId => f.write_str("another rule has the same id"),
            Self::Cycle(ids) => {
                f.write_str("circular dependency between rules: ")?;
                for id in ids {
                    write!(f, "`{id}` uses ")?;
                }
                match ids.first() {
                    Some(first) => write!(f, "`{first}`"),
                    None => Ok(()),
                }
            }
            Self::NoEvent => f.write_str("the rule contains only absent events"),
            Self::DuplicateEvent(name) => write!(f, "two events are named `{name}`"),
            Self::NoKindOrTag(name) => write!(f, "event `{name}` has neither a kind nor a tag"),
            Self::UnknownEvent(name) => write!(f, "no event is named `{name}`"),
            Self::SameEvent(name) => write!(f, "event `{name}` is compared with itself"),
            Self::EmptyRelation => f.write_str("a relation does not refer to an event"),
            Self::NoSingleEvent(name) => write!(
                f,
                "event `{name}` is not compared with an event without `count`"
            ),
            Self::DifferentAlone(name) => write!(
                f,
                "`different` requires another event in addition to `{name}`"
            ),
            Self::DifferentCounts(field) => write!(
                f,
                "`different` for the {field} refers to more than one event with `count` or `sum`"
            ),
            Self::SharedAlone(name) => {
                write!(f, "`shared` requires another event in addition to `{name}`")
            }
            Self::SharedCounts(field) => write!(
                f,
                "`shared` for the {field} refers to more than one event with `count` or `sum`"
            ),
            Self::ZeroHops(kind) => write!(f, "the maximum number of `{kind}` links is zero"),
            Self::InvalidMinPercent(percent) => {
                write!(
                    f,
                    "`min_percent` is {percent}, but must be between 1 and 100"
                )
            }
            Self::MinPercentRelation => {
                f.write_str("`min_percent` requires `linked`, or `same` with a group")
            }
            Self::MinPercentCount => f.write_str(
                "`min_percent` requires a relation to exactly one event with `count` or `sum`",
            ),
            Self::NoTimeLimit(name) => {
                write!(f, "no time limit connects event `{name}` to the others")
            }
            Self::ReversedTime { from, to } => write!(
                f,
                "the minimum time from `{from}` to `{to}` exceeds the maximum"
            ),
            Self::ZeroCount(name) => write!(f, "event `{name}` has a minimum count of zero"),
            Self::ZeroListedEvents(name) => {
                write!(f, "`max_listed_events` of event `{name}` is zero")
            }
            Self::ListedEventsWithoutCount(name) => write!(
                f,
                "`max_listed_events` of event `{name}` requires `count` or `sum`"
            ),
            Self::ListedEventsWithCause(name) => {
                write!(f, "`max_listed_events` of event `{name}` requires `emit`")
            }
            Self::InvalidSum { event, value } => write!(
                f,
                "the sum of `{value}` of event `{event}` requires a positive minimum"
            ),
            Self::ToleranceOperator(operator) => {
                write!(f, "a tolerance requires `gt` or `lt`, found `{operator}`")
            }
            Self::NegativeTolerance(tolerance) => write!(
                f,
                "`{}` is {}, but must not be negative",
                tolerance.key(),
                tolerance.number().get()
            ),
            Self::SumWithoutCount(name) => write!(
                f,
                "a relation compares the sum of event `{name}`, which requires `count` or `sum`"
            ),
            Self::SumWithSpan(name) => write!(
                f,
                "a relation compares the sum of event `{name}`, which cannot contain `span`"
            ),
            Self::EmptySpan(name) => write!(f, "the time span of event `{name}` is not positive"),
            Self::NoSpan(name) => write!(
                f,
                "event `{name}` requires a time span for its count or sum"
            ),
            Self::ImpossibleLimit { event, value } => {
                write!(f, "the limit for `{value}` of event `{event}` is invalid")
            }
            Self::InvalidPeers { event, value } => write!(
                f,
                "`peers` for `{value}` of event `{event}` requires a positive count, time span \
                 and ratio"
            ),
            Self::CauseNotSingle(name) => write!(f, "the cause `{name}` has a count"),
            Self::NoEffect(name) => {
                write!(f, "the rule contains no event besides the cause `{name}`")
            }
            Self::AbsentEntity(name) => {
                write!(f, "event `{name}` is absent and cannot provide the entity")
            }
            Self::TimeNotSingle(name) => {
                write!(f, "event `{name}` has a count and cannot provide the time")
            }
            Self::CauseInGroup => f.write_str(
                "a rule in `first_match` or `unique_match` requires `emit` instead of `cause`",
            ),
            Self::BaseNotSingle(name) => write!(
                f,
                "event `{name}` has a count and cannot provide the entity of a rule in \
                 `first_match` or `unique_match`"
            ),
            Self::ProvisionalCause => {
                f.write_str("`provisional` requires `emit` instead of `cause`")
            }
            Self::PreferLargestWithoutCause => {
                f.write_str("`prefer_largest` requires `cause` instead of `emit`")
            }
            Self::SilentNotCause(name) => {
                write!(f, "event `{name}` is not the cause and cannot be silent")
            }
            Self::SilentKind(name) => write!(
                f,
                "silent event `{name}` requires exactly one kind and no tag or limit"
            ),
            Self::SilentWithoutLink(name) => {
                write!(f, "silent event `{name}` requires a link relation")
            }
            Self::UnknownFunction(name) => {
                write!(f, "no function is registered with the name `{name}`")
            }
            Self::SeveralCounts(name) => write!(
                f,
                "function `{name}` refers to more than one event with `count` or `sum`"
            ),
            Self::SilentInFunction { function, event } => {
                write!(f, "function `{function}` refers to silent event `{event}`")
            }
            Self::SilentInValue(name) => {
                write!(f, "a relation compares a value of silent event `{name}`")
            }
            Self::UnknownLinkKind(kind) => {
                write!(f, "the topology does not contain a `{kind}` link")
            }
            Self::NoPaths(kind) => write!(f, "no origin has an outgoing `{kind}` link"),
            Self::UnknownGroupKind(kind) => {
                write!(f, "the topology does not contain a `{kind}` group")
            }
            Self::UnusedIgnore(field) => {
                write!(
                    f,
                    "`ignore` refers to the {field}, which no `same` or `shared` relation uses"
                )
            }
            Self::IgnoredNumber(field) => write!(
                f,
                "`ignore` contains a number for the {field}, which requires a text in quotes"
            ),
            Self::InvalidWeight(kind) => write!(
                f,
                "the weight of `{kind}` requires a number from 0 to 1000000 or the name of a value"
            ),
            Self::DuplicateWeight(kind) => {
                write!(f, "`weights` contains the kind `{kind}` more than once")
            }
            Self::UnusedWeight(kind) => {
                write!(
                    f,
                    "`weights` contains the kind `{kind}`, which no rule selects"
                )
            }
            Self::OnceNotSingle(name) => {
                write!(f, "event `{name}` has a count and cannot contain `once`")
            }
            Self::OnceWithSilent(name) => write!(
                f,
                "event `{name}` contains `once`, which a rule with a silent event does not support"
            ),
            Self::ReversedPeriod => {
                f.write_str("the period in `valid` ends at or before its start")
            }
            Self::NoReason => f.write_str("the reason of an exception is empty"),
            Self::NoCondition(reason) => write!(
                f,
                "the exception `{reason}` has neither an entity, a value nor a period"
            ),
            Self::EmptyPeriod(reason) => write!(
                f,
                "the period of the exception `{reason}` ends at or before its start"
            ),
            Self::UnknownRule(id) => {
                write!(
                    f,
                    "an exception refers to the rule `{id}`, which does not exist"
                )
            }
        }
    }
}
