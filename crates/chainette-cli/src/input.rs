use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fmt::Display;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::{fs, io};

use chainette::{
    Correlator, Errors, Event, EventError, EventLines, Functions, LineError, RuleFile, RuleSet,
    Topology,
};

use crate::output::printable;

/// The maximum number of errors that are printed for an event file.
const MAX_ERRORS: usize = 100;

/// Reads a file, or the standard input if the path is `-`.
fn bytes(path: &str) -> Result<Vec<u8>, String> {
    if path == "-" {
        let mut bytes = Vec::new();
        return io::stdin()
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(|error| format!("standard input: {error}"));
    }
    fs::read(path).map_err(|error| format!("{path}: {error}"))
}

pub fn text(path: &str) -> Result<String, String> {
    String::from_utf8(bytes(path)?).map_err(|error| {
        let valid = &error.as_bytes()[..error.utf8_error().valid_up_to()];
        let line = 1 + valid.iter().filter(|&&byte| byte == b'\n').count();
        format!("{path}:{line}: the text is not UTF-8")
    })
}

/// Reads a rule file, or all rule files of a directory.
pub fn rules(path: &str) -> Result<(RuleSet, Vec<RuleFile>), String> {
    let mut paths = Vec::new();
    if path != "-" && Path::new(path).is_dir() {
        add_rule_files(Path::new(path), &mut Vec::new(), &mut paths)?;
        if paths.is_empty() {
            return Err(format!("{path}: the directory contains no YAML file"));
        }
        paths.sort();
    } else {
        paths.push(path.to_owned());
    }
    let mut texts = Vec::new();
    let mut errors = Vec::new();
    for path in paths {
        match text(&path) {
            Ok(text) => texts.push((path, text)),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    RuleSet::from_yaml_files(texts, Functions::new()).map_err(|errors| {
        let lines = errors.as_slice().iter().map(|error| match error.path() {
            Some(_) => error.to_string(),
            None => format!("{path}: {error}"),
        });
        lines.collect::<Vec<_>>().join("\n")
    })
}

/// Adds the YAML files of a directory and its subdirectories. Hidden entries are
/// skipped. `parents` contains the directories that are being read.
fn add_rule_files(
    directory: &Path,
    parents: &mut Vec<PathBuf>,
    paths: &mut Vec<String>,
) -> Result<(), String> {
    let failed = |error: io::Error| format!("{}: {error}", directory.display());
    let resolved = directory.canonicalize().map_err(failed)?;
    if parents.contains(&resolved) {
        return Err(format!(
            "{}: the directory contains itself",
            directory.display()
        ));
    }
    parents.push(resolved);
    for entry in fs::read_dir(directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let path = entry.path();
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        if path.is_dir() {
            add_rule_files(&path, parents, paths)?;
            continue;
        }
        let is_yaml = path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
        });
        if is_yaml {
            let text = path.to_str();
            let text = text.ok_or_else(|| format!("`{}` is not UTF-8", path.display()))?;
            paths.push(text.to_owned());
        }
    }
    parents.pop();
    Ok(())
}

pub fn topology(path: Option<&str>) -> Result<Topology, String> {
    let Some(path) = path else {
        return Ok(Topology::default());
    };
    Topology::from_yaml(&text(path)?).map_err(|errors| located(path, &errors))
}

/// Returns the correlator and the rule files.
pub fn correlator(
    rules_path: &str,
    topology_path: Option<&str>,
) -> Result<(Correlator, Vec<RuleFile>), String> {
    let ((rules, files), topology) = match (rules(rules_path), topology(topology_path)) {
        (Ok(rules), Ok(topology)) => (rules, topology),
        (rules, topology) => {
            let errors: Vec<String> = [rules.err(), topology.err()]
                .into_iter()
                .flatten()
                .collect();
            return Err(errors.join("\n"));
        }
    };
    let correlator = Correlator::new(rules, topology).map_err(|errors| {
        let lines = errors.as_slice().iter().map(|error| {
            let rule = error.rule();
            let mut files = files.iter();
            let file = files.find(|file| file.rules().iter().any(|id| Some(id.as_str()) == rule));
            format!("{}: {error}", file.map_or(rules_path, RuleFile::path))
        });
        lines.collect::<Vec<_>>().join("\n")
    })?;
    Ok((correlator, files))
}

/// Requires that a file to be written is neither one of the inputs nor inside an
/// input directory. Different forms of a path and symbolic links are resolved.
pub fn check_output<'a>(
    output: &str,
    inputs: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let path = Path::new(output);
    let resolved = path.canonicalize().or_else(|_| {
        let directory = path.parent().filter(|parent| *parent != Path::new(""));
        let directory = directory.unwrap_or(Path::new(".")).canonicalize()?;
        Ok(directory.join(path.file_name().unwrap_or_default()))
    });
    let resolved = resolved.map_err(|error: io::Error| format!("{output}: {error}"))?;
    for input in inputs.into_iter().filter(|input| *input != "-") {
        let Ok(input_path) = Path::new(input).canonicalize() else {
            continue;
        };
        if resolved == input_path {
            return Err(format!("`--html {output}` is an input file"));
        }
        if input_path.is_dir() && resolved.starts_with(&input_path) {
            return Err(format!("`--html {output}` is inside the directory {input}"));
        }
    }
    Ok(())
}

/// The events of a file.
pub struct Events {
    path: String,
    lines: EventLines,
}

impl Events {
    pub fn read(path: &str) -> Result<Self, String> {
        Ok(Self {
            path: path.to_owned(),
            lines: EventLines::from_json(&bytes(path)?),
        })
    }

    pub fn events(&self) -> &[Event] {
        self.lines.events()
    }

    /// Returns the latest event with its path and line.
    pub fn latest(&self) -> Option<(String, &Event)> {
        let events = self.lines.iter();
        let (line, event) = events.max_by_key(|(line, event)| (event.at(), Reverse(*line)))?;
        Some((format!("{}:{line}", self.path), event))
    }

    /// Returns an error if a line contains no event.
    pub fn require_readable(&self) -> Result<(), String> {
        if self.lines.unreadable().is_empty() {
            return Ok(());
        }
        Err(self.errors(&[]))
    }

    /// Returns the errors of the unreadable lines and the given errors in the order of
    /// the lines.
    pub fn errors(&self, errors: &[EventError]) -> String {
        let lines = self.lines.errors(errors);
        let shown = lines.iter().take(MAX_ERRORS);
        let mut shown: Vec<String> = shown
            .map(|error| format!("{}:{}: {}", self.path, error.line(), error.problem()))
            .map(|error| printable(&error))
            .collect();
        if lines.len() > MAX_ERRORS {
            let further = lines.len() - MAX_ERRORS;
            shown.push(format!("{}: {further} further errors", self.path));
        }
        shown.join("\n")
    }

    /// Returns the number of lines with one of the given errors or without an event.
    pub fn excluded(&self, errors: &[EventError]) -> usize {
        let lines = self.lines.errors(errors);
        let lines: BTreeSet<usize> = lines.iter().map(LineError::line).collect();
        lines.len()
    }
}

/// Adds the path to each error.
pub fn located<E: Display>(path: &str, errors: &Errors<E>) -> String {
    let lines = errors.as_slice().iter().map(|error| {
        let error = printable(&error.to_string());
        match error.strip_prefix("line ") {
            Some(error) => format!("{path}:{error}"),
            None => format!("{path}: {error}"),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}
