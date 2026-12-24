mod check;
mod error;
mod order;

use std::collections::BTreeSet;

pub use error::{RuleError, RuleProblem};

use crate::{Errors, TimeSpan, Topology};

/// What an event is compared or counted by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Field {
    /// The entity where the event occurred.
    Entity,
    /// A group of this kind. Two entities are the same by it when they share
    /// such a group.
    Group(String),
    /// The event type.
    Kind,
    /// A tag. Two events are the same by tag when they share one.
    Tag,
    /// A named value. An event without it is the same as no other.
    Value(String),
}

impl Field {
    /// The groups of this kind.
    pub fn group(kind: impl Into<String>) -> Self {
        Self::Group(kind.into())
    }

    /// The value with this name.
    pub fn value(name: impl Into<String>) -> Self {
        Self::Value(name.into())
    }
}

/// Bounds for a named number of an event. An event without the number is
/// outside them.
#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub(crate) value: String,
    pub(crate) above: Option<(f64, bool)>,
    pub(crate) below: Option<(f64, bool)>,
}

impl Limit {
    /// Bounds for the value with this name.
    pub fn on(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            above: None,
            below: None,
        }
    }

    /// The number is greater than `bound`.
    pub fn gt(mut self, bound: f64) -> Self {
        self.above = Some((bound, false));
        self
    }

    /// The number is `bound` or greater.
    pub fn gte(mut self, bound: f64) -> Self {
        self.above = Some((bound, true));
        self
    }

    /// The number is less than `bound`.
    pub fn lt(mut self, bound: f64) -> Self {
        self.below = Some((bound, false));
        self
    }

    /// The number is `bound` or less.
    pub fn lte(mut self, bound: f64) -> Self {
        self.below = Some((bound, true));
        self
    }
}

/// How many events a pattern needs when it is not a single one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    pub(crate) at_least: u32,
    pub(crate) distinct: Option<Field>,
    pub(crate) within: Option<TimeSpan>,
}

impl Count {
    /// At least this many events.
    pub fn at_least(count: u32) -> Self {
        Self {
            at_least: count,
            distinct: None,
            within: None,
        }
    }

    /// Counts the different values of a field instead of the events.
    pub fn distinct(mut self, field: Field) -> Self {
        self.distinct = Some(field);
        self
    }

    /// The count is reached within this time.
    pub fn within(mut self, span: TimeSpan) -> Self {
        self.within = Some(span);
        self
    }
}

/// How many events a pattern stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Quantity {
    /// Exactly one event. The rule is checked for each.
    One,
    /// All events that fit, provided there are enough.
    Many(Count),
    /// No event.
    None,
}

/// The events that take part in a rule under one name.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub(crate) name: String,
    pub(crate) kinds: BTreeSet<String>,
    pub(crate) tags: BTreeSet<String>,
    pub(crate) limits: Vec<Limit>,
    pub(crate) quantity: Quantity,
    pub(crate) silent: bool,
}

impl Pattern {
    fn new(name: impl Into<String>, quantity: Quantity) -> Self {
        Self {
            name: name.into(),
            kinds: BTreeSet::new(),
            tags: BTreeSet::new(),
            limits: Vec::new(),
            quantity,
            silent: false,
        }
    }

    /// A single event.
    pub fn one(name: impl Into<String>) -> Self {
        Self::new(name, Quantity::One)
    }

    /// Several events.
    pub fn many(name: impl Into<String>, count: Count) -> Self {
        Self::new(name, Quantity::Many(count))
    }

    /// The absence of an event.
    pub fn none(name: impl Into<String>) -> Self {
        Self::new(name, Quantity::None)
    }

    /// Accepts events of this type. Given more than once, any of them fits.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kinds.insert(kind.into());
        self
    }

    /// Accepts events with this tag. Given more than once, any of them fits.
    /// With a type as well, both have to fit.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.insert(tag.into());
        self
    }

    /// Accepts events whose number is within the limit. All limits have to fit.
    pub fn limit(mut self, limit: Limit) -> Self {
        self.limits.push(limit);
        self
    }

    /// Also considers entities that sent no such event. Allowed for the cause
    /// of a rule.
    pub fn or_silent(mut self) -> Self {
        self.silent = true;
        self
    }
}

/// How the events of a rule belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Relation {
    /// The named events agree on a field.
    Same {
        /// The field they share.
        field: Field,
        /// The names. A single name groups the events of that pattern.
        of: Vec<String>,
    },
    /// Links lead from the entity of one event to that of the other.
    Linked {
        /// The kind of the links.
        kind: String,
        /// The name of the event at the start.
        from: String,
        /// The name of the event at the end.
        to: String,
        /// The most links between them.
        hops: u32,
    },
    /// The entity of `to` is reached from no origin when that of `from` fails.
    CutOff {
        /// The kind of the links.
        kind: String,
        /// The name of the event at the failed entity.
        from: String,
        /// The name of the event at the unreachable entity.
        to: String,
    },
}

impl Relation {
    /// The named events agree on `field`.
    pub fn same<S: Into<String>>(field: Field, of: impl IntoIterator<Item = S>) -> Self {
        Self::Same {
            field,
            of: of.into_iter().map(Into::into).collect(),
        }
    }

    /// One link of `kind` leads from the entity of `from` to that of `to`.
    pub fn linked(kind: impl Into<String>, from: impl Into<String>, to: impl Into<String>) -> Self {
        Self::linked_within(kind, from, to, 1)
    }

    /// At most `hops` links of `kind` lead from `from` to `to`.
    pub fn linked_within(
        kind: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
        hops: u32,
    ) -> Self {
        Self::Linked {
            kind: kind.into(),
            from: from.into(),
            to: to.into(),
            hops,
        }
    }

    /// `to` is unreachable when `from` fails.
    pub fn cut_off(
        kind: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        Self::CutOff {
            kind: kind.into(),
            from: from.into(),
            to: to.into(),
        }
    }
}

/// How long after `from` the event `to` occurs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeLimit {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) min: TimeSpan,
    pub(crate) max: TimeSpan,
}

impl TimeLimit {
    /// `to` occurs at the time of `from` or up to `max` later.
    pub fn new(from: impl Into<String>, to: impl Into<String>, max: TimeSpan) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            min: TimeSpan::ZERO,
            max,
        }
    }

    /// The least time between them. A negative span lets `to` occur first.
    pub fn min(mut self, min: TimeSpan) -> Self {
        self.min = min;
        self
    }
}

/// What a rule gives when it matches.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// Links the named event as the cause of the others.
    Cause(String),
    /// Creates an event that other rules can use.
    Emit {
        /// The type of the new event.
        kind: String,
        /// The name of the event that gives the entity. Of several, the latest.
        entity: String,
        /// The values copied from the matched events.
        keep: BTreeSet<String>,
    },
}

impl Outcome {
    /// The event `name` is the cause of the others.
    pub fn cause(name: impl Into<String>) -> Self {
        Self::Cause(name.into())
    }

    /// Creates an event of type `kind` at the entity of the event `entity`.
    pub fn emit(kind: impl Into<String>, entity: impl Into<String>) -> Self {
        Self::Emit {
            kind: kind.into(),
            entity: entity.into(),
            keep: BTreeSet::new(),
        }
    }

    /// Copies a value to the created event. A cause has none to copy.
    pub fn keep(mut self, value: impl Into<String>) -> Self {
        if let Self::Emit { keep, .. } = &mut self {
            keep.insert(value.into());
        }
        self
    }
}

/// One rule, built from its parts. It is checked by [`RuleSetBuilder::build`].
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub(crate) id: String,
    pub(crate) version: u32,
    pub(crate) patterns: Vec<Pattern>,
    pub(crate) relations: Vec<Relation>,
    pub(crate) times: Vec<TimeLimit>,
    pub(crate) outcome: Outcome,
}

impl Rule {
    /// A rule without events.
    pub fn new(id: impl Into<String>, outcome: Outcome) -> Self {
        Self {
            id: id.into(),
            version: 1,
            patterns: Vec::new(),
            relations: Vec::new(),
            times: Vec::new(),
            outcome,
        }
    }

    /// The version shown with every result of the rule. The default is 1.
    pub fn with_version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    /// Adds events that take part.
    pub fn event(mut self, pattern: Pattern) -> Self {
        self.patterns.push(pattern);
        self
    }

    /// Adds a relation. All have to hold.
    pub fn relate(mut self, relation: Relation) -> Self {
        self.relations.push(relation);
        self
    }

    /// Adds a time limit. All have to hold.
    pub fn time(mut self, limit: TimeLimit) -> Self {
        self.times.push(limit);
        self
    }

    /// The id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The version.
    pub fn version(&self) -> u32 {
        self.version
    }

    pub(crate) fn pattern(&self, name: &str) -> Option<&Pattern> {
        self.patterns.iter().find(|pattern| pattern.name == name)
    }
}

/// Rules that passed every check. It cannot change after it is built.
///
/// ```
/// use chainette::{Count, Outcome, Pattern, Relation, Rule, RuleSet, TimeLimit, TimeSpan};
///
/// let overheats = Rule::new("coolant-loss-overheats", Outcome::cause("loss"))
///     .event(Pattern::one("loss").kind("coolant_pressure_low"))
///     .event(Pattern::many("hot", Count::at_least(1)).kind("spindle_overheat"))
///     .relate(Relation::linked("supplies", "loss", "hot"))
///     .time(TimeLimit::new("loss", "hot", TimeSpan::from_mins(15)));
/// let rules = RuleSet::builder().rule(overheats).build()?;
/// assert_eq!(rules.rules()[0].id(), "coolant-loss-overheats");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
    context: BTreeSet<String>,
}

impl RuleSet {
    /// An empty builder.
    pub fn builder() -> RuleSetBuilder {
        RuleSetBuilder::default()
    }

    /// The rules in the order they are applied: a rule comes after those that
    /// create its events, and otherwise by id.
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Whether events of this type are only context: they can take part in a
    /// rule, but need no explanation when they do not.
    pub fn is_context(&self, kind: &str) -> bool {
        self.context.contains(kind)
    }

    /// Checks that the topology has what the rules refer to.
    pub fn check_topology(&self, topology: &Topology) -> Result<(), Errors<RuleError>> {
        Errors::check(
            self.rules
                .iter()
                .flat_map(|rule| check::topology(rule, topology))
                .collect(),
        )
    }
}

/// Collects rules for a [`RuleSet`].
#[derive(Debug, Clone, Default)]
pub struct RuleSetBuilder {
    rules: Vec<Rule>,
    context: BTreeSet<String>,
}

impl RuleSetBuilder {
    /// Adds a rule.
    pub fn rule(mut self, rule: Rule) -> Self {
        self.rules.push(rule);
        self
    }

    /// Marks an event type as context.
    pub fn context(mut self, kind: impl Into<String>) -> Self {
        self.context.insert(kind.into());
        self
    }

    /// Checks every rule and reports all errors at once.
    pub fn build(self) -> Result<RuleSet, Errors<RuleError>> {
        let mut errors: Vec<RuleError> = self.rules.iter().flat_map(check::rule).collect();
        let mut ids = BTreeSet::new();
        for rule in &self.rules {
            if !ids.insert(rule.id.as_str()) {
                errors.push(RuleError::new(rule, RuleProblem::DuplicateId));
            }
        }
        let ordered = order::by_dependency(self.rules);
        errors.extend(ordered.as_ref().err().cloned());
        Errors::check(errors)?;
        Ok(RuleSet {
            rules: ordered.unwrap_or_default(),
            context: self.context,
        })
    }
}
