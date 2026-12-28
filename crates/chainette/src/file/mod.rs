mod format;

use std::error::Error;
use std::fmt;

use serde::Deserialize;

use crate::{Errors, Field, Functions, RuleError, RuleProblem, RuleSet, Topology, TopologyError};
use format::{RulesFile, TopologyFile};

impl RuleSet {
    /// Reads and validates rules in YAML format. The [reference] describes the
    /// file format.
    ///
    /// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md
    ///
    /// ```
    /// use chainette::RuleSet;
    ///
    /// let rules = RuleSet::from_yaml(
    ///     "
    /// rules:
    ///   - id: coolant-loss-overheats
    ///     events:
    ///       - { as: loss, kind: coolant_pressure_low }
    ///       - { as: hot, kind: spindle_overheat, count: { gte: 1 } }
    ///     relate: [{ linked: supplies, from: loss, to: hot }]
    ///     time: [{ from: loss, to: hot, max: 15m }]
    ///     cause: loss
    /// ",
    /// )?;
    /// assert_eq!(rules.rules()[0].id(), "coolant-loss-overheats");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml(text: &str) -> Result<Self, Errors<FileError>> {
        Self::from_yaml_with(text, Functions::new())
    }

    /// Reads and validates rules in YAML format that use functions.
    ///
    /// ```
    /// use chainette::{Functions, RuleSet};
    ///
    /// let functions = Functions::new().with("in_order_of_id", |events| {
    ///     events[0].id() < events[1].id()
    /// });
    /// let rules = RuleSet::from_yaml_with(
    ///     "
    /// rules:
    ///   - id: restarted
    ///     events: [{ as: stop, kind: stopped }, { as: start, kind: started }]
    ///     relate: [{ function: in_order_of_id, of: [stop, start] }]
    ///     time: [{ from: stop, to: start, max: 15m }]
    ///     emit: { kind: restarted, entity: start }
    /// ",
    ///     functions,
    /// )?;
    /// assert_eq!(rules.rules()[0].id(), "restarted");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml_with(text: &str, functions: Functions) -> Result<Self, Errors<FileError>> {
        let file: RulesFile = read(text)?;
        let mut rules = Self::builder().functions(functions.clone());
        for kind in file.context {
            rules = rules.context(kind);
        }
        let mut errors = Vec::new();
        let mut ignored = Vec::new();
        for entry in file.ignore {
            let line = entry.referenced.line();
            let field = entry.value.field().clone();
            if entry.value.is_empty() {
                errors.push(FileError {
                    line: Some(line),
                    problem: FileProblem::EmptyIgnore(field.clone()),
                });
            }
            rules = entry.value.add_to(rules);
            ignored.push((field, line));
        }
        let mut lines = Vec::new();
        for entry in file.rules {
            let line = entry.referenced.line();
            let id = entry.value.id.clone();
            match entry.value.into_rule() {
                Ok(rule) => {
                    let alone = Self::builder().functions(functions.clone());
                    if let Err(found) = alone.rule(rule.clone()).build() {
                        errors.extend(found.map(|error| FileError::rule(Some(line), error)));
                    }
                    rules = rules.rule(rule);
                }
                Err(problems) => errors.extend(problems.into_iter().map(|problem| FileError {
                    line: Some(line),
                    problem,
                })),
            }
            lines.push((id, line));
        }
        let built = rules.build();
        for error in built.as_ref().err().into_iter().flat_map(Errors::as_slice) {
            let known = |found: &FileError| matches!(&found.problem, FileProblem::Rule(rule) if rule == error);
            if errors.iter().any(known) {
                continue;
            }
            let mut same_id = lines
                .iter()
                .filter(|(id, _)| Some(id.as_str()) == error.rule())
                .map(|(_, line)| *line);
            let line = match error.problem() {
                RuleProblem::UnusedIgnore(field) | RuleProblem::IgnoredNumber(field) => ignored
                    .iter()
                    .find(|(of, _)| of == field)
                    .map(|(_, line)| *line),
                RuleProblem::DuplicateId => same_id.next_back(),
                _ => same_id.next(),
            };
            errors.push(FileError::rule(line, error.clone()));
        }
        errors.sort_by_key(|error| error.line);
        Errors::check(errors)?;
        Ok(built.unwrap_or_default())
    }
}

impl Topology {
    /// Reads and validates a topology in YAML format. The [reference] describes
    /// the file format.
    ///
    /// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md
    pub fn from_yaml(text: &str) -> Result<Self, Errors<FileError>> {
        let file: TopologyFile = read(text)?;
        file.builder().build().map_err(|found| {
            found.map(|error| FileError {
                line: file.line_of(&error),
                problem: FileProblem::Topology(error),
            })
        })
    }
}

fn read<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, Errors<FileError>> {
    serde_saphyr::from_str(text).map_err(|error| {
        let error = error.without_snippet();
        let location = error.location();
        let message = match error {
            serde_saphyr::Error::DuplicateMappingKey { key: Some(key), .. } => {
                format!("the key `{key}` is given twice")
            }
            _ => error.to_string(),
        };
        let position = location.map(|at| format!(" at line {}, column {}", at.line(), at.column()));
        let message = position
            .and_then(|position| message.strip_suffix(&position))
            .unwrap_or(&message);
        Errors::one(FileError {
            line: location.map(|at| at.line()),
            problem: FileProblem::Yaml(message.to_owned()),
        })
    })
}

/// An error in a rule or topology file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    line: Option<u64>,
    problem: FileProblem,
}

impl FileError {
    fn rule(line: Option<u64>, error: RuleError) -> Self {
        Self {
            line,
            problem: FileProblem::Rule(error),
        }
    }

    /// Returns the line number, starting at 1. For an error in a rule, the
    /// number refers to the first line of the rule.
    pub fn line(&self) -> Option<u64> {
        self.line
    }

    /// Returns the problem.
    pub fn problem(&self) -> &FileProblem {
        &self.problem
    }
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        write!(f, "{}", self.problem)
    }
}

impl Error for FileError {}

/// The problem described by a [`FileError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileProblem {
    /// The text is not valid YAML, or contains an unknown key, a missing key or a
    /// value of an invalid type.
    Yaml(String),
    /// Two mutually exclusive keys are given.
    BothKeys {
        /// The rule.
        rule: String,
        /// The keys.
        keys: [&'static str; 2],
    },
    /// The rule has neither `cause` nor `emit`.
    NoOutcome(String),
    /// A relation has an invalid combination of keys.
    RelationForm(String),
    /// An entry has `span` without `count` and `sum`.
    SpanWithoutCount {
        /// The rule.
        rule: String,
        /// The event.
        event: String,
    },
    /// An entry of `ignore` has neither `values` nor `above`.
    EmptyIgnore(Field),
    /// A rule is invalid.
    Rule(RuleError),
    /// The topology is invalid.
    Topology(TopologyError),
}

impl fmt::Display for FileProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Yaml(message) => f.write_str(message),
            Self::BothKeys {
                rule,
                keys: [first, second],
            } => write!(
                f,
                "rule `{rule}`: `{first}` and `{second}` are given together"
            ),
            Self::NoOutcome(rule) => {
                write!(f, "rule `{rule}`: neither `cause` nor `emit` is given")
            }
            Self::RelationForm(rule) => write!(
                f,
                "rule `{rule}`: a relation has `same`, `different` or `function` with `of`, or \
                 `linked` or `cut_off` with `from` and `to`"
            ),
            Self::SpanWithoutCount { rule, event } => {
                write!(
                    f,
                    "rule `{rule}`: event `{event}` has `span` without `count` or `sum`"
                )
            }
            Self::EmptyIgnore(field) => {
                write!(
                    f,
                    "`ignore` for the {field} has neither `values` nor `above`"
                )
            }
            Self::Rule(error) => write!(f, "{error}"),
            Self::Topology(error) => write!(f, "{error}"),
        }
    }
}
