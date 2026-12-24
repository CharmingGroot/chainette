mod format;

use std::error::Error;
use std::fmt;

use serde::Deserialize;

use crate::{Errors, RuleError, RuleProblem, RuleSet, Topology, TopologyError};
use format::{RulesFile, TopologyFile};

impl RuleSet {
    /// Reads rules from YAML and checks them. The format is described in
    /// `docs/RULES.md`.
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
        let file: RulesFile = read(text)?;
        let mut rules = Self::builder();
        for kind in file.context {
            rules = rules.context(kind);
        }
        let mut errors = Vec::new();
        let mut lines = Vec::new();
        for entry in file.rules {
            let line = entry.referenced.line();
            let id = entry.value.id.clone();
            match entry.value.into_rule() {
                Ok(rule) => {
                    if let Err(found) = Self::builder().rule(rule.clone()).build() {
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
            let mut same_id = lines.iter().filter(|(id, _)| id == error.rule());
            let entry = match error.problem() {
                RuleProblem::DuplicateId => same_id.next_back(),
                _ => same_id.next(),
            };
            errors.push(FileError::rule(entry.map(|(_, line)| *line), error.clone()));
        }
        errors.sort_by_key(|error| error.line);
        Errors::check(errors)?;
        Ok(built.unwrap_or_default())
    }
}

impl Topology {
    /// Reads links, groups and origins from YAML and checks them. The format
    /// is described in `docs/RULES.md`.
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

    /// The line, counted from 1. For an error in a rule, its first line.
    pub fn line(&self) -> Option<u64> {
        self.line
    }

    /// What is wrong.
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

/// What is wrong with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileProblem {
    /// The text is not YAML, or has an unknown key, a missing key or a value
    /// of the wrong form.
    Yaml(String),
    /// Two keys are given of which only one can apply.
    BothKeys {
        /// The rule.
        rule: String,
        /// The keys.
        keys: [&'static str; 2],
    },
    /// The rule has no result.
    NoOutcome(String),
    /// A relation is not one of the known forms.
    RelationForm(String),
    /// An event has a time to count in, but no count.
    SpanWithoutCount {
        /// The rule.
        rule: String,
        /// The event.
        event: String,
    },
    /// A rule was read and is wrong.
    Rule(RuleError),
    /// The topology was read and is wrong.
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
                "rule `{rule}`: a relation has `same` and `of`, or `linked` or `cut_off` with \
                 `from` and `to`"
            ),
            Self::SpanWithoutCount { rule, event } => {
                write!(
                    f,
                    "rule `{rule}`: event `{event}` has `span` without `count`"
                )
            }
            Self::Rule(error) => write!(f, "{error}"),
            Self::Topology(error) => write!(f, "{error}"),
        }
    }
}
