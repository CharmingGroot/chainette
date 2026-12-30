//! Rule and topology files.

use std::fmt::Display;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::{fs, io};

use chainette::{Correlator, Errors, Functions, RuleFile, RuleSet, Settings, Topology};

/// Reads a file, or the standard input if the path is `-`.
pub fn bytes(path: &str) -> Result<Vec<u8>, String> {
    if path == "-" {
        let mut bytes = Vec::new();
        return io::stdin()
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(|error| format!("standard input: {error}"));
    }
    fs::read(path).map_err(|error| format!("{path}: {error}"))
}

/// Reads a text in UTF-8.
pub fn text(path: &str) -> Result<String, String> {
    String::from_utf8(bytes(path)?).map_err(|error| {
        let valid = &error.as_bytes()[..error.utf8_error().valid_up_to()];
        let line = 1 + valid.iter().filter(|&&byte| byte == b'\n').count();
        format!("{path}:{line}: the text is not UTF-8")
    })
}

/// The paths of the files that define a correlator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paths {
    /// The rule file, or the directory with rule files.
    pub rules: String,
    /// The topology file, or the directory with topology files.
    pub topology: Option<String>,
    /// The file with the values of the settings.
    pub settings: Option<String>,
}

/// The content of a rule file, or of all rule files of a directory.
#[derive(Debug)]
pub struct Rules {
    /// The rules of all files.
    pub rules: RuleSet,
    /// The metadata of the files in the order of their paths.
    pub files: Vec<RuleFile>,
    /// The texts of the files in the same order.
    pub texts: Vec<String>,
    /// The text of the settings file.
    pub settings: Option<String>,
}

/// Reads a rule file, or all rule files of a directory, and applies the settings. The error
/// contains one line for each problem.
pub fn rules(paths: &Paths) -> Result<Rules, String> {
    let settings = paths.settings.as_deref().map(settings).transpose();
    let (settings, error) = match settings {
        Ok(settings) => (settings, None),
        Err(error) => (None, Some(error)),
    };
    let (settings, settings_text) = settings.unzip();
    match (
        read_rules(&paths.rules, &settings.unwrap_or_default()),
        error,
    ) {
        (Ok(rules), None) => Ok(Rules {
            settings: settings_text,
            ..rules
        }),
        (rules, error) => {
            let errors: Vec<String> = rules.err().into_iter().chain(error).collect();
            Err(errors.join("\n"))
        }
    }
}

/// Reads a YAML file, or all YAML files of a directory in the order of their paths.
fn yaml_texts(path: &str) -> Result<Vec<(String, String)>, String> {
    let mut paths = Vec::new();
    if path != "-" && Path::new(path).is_dir() {
        add_yaml_files(Path::new(path), &mut Vec::new(), &mut paths)?;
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
    Ok(texts)
}

fn read_rules(path: &str, settings: &Settings) -> Result<Rules, String> {
    let texts = yaml_texts(path)?;
    let named = texts.iter().map(|(path, text)| (path.as_str(), text));
    let rules = RuleSet::from_yaml_files_with(named, Functions::new(), settings);
    let (rules, files) = rules.map_err(|errors| {
        let lines = errors.as_slice().iter().map(|error| match error.path() {
            Some(_) => error.to_string(),
            None => format!("{path}: {error}"),
        });
        lines.collect::<Vec<_>>().join("\n")
    })?;
    Ok(Rules {
        rules,
        files,
        texts: texts.into_iter().map(|(_, text)| text).collect(),
        settings: None,
    })
}

/// Adds the YAML files of a directory and its subdirectories. Hidden entries are
/// skipped. `parents` contains the directories that are being read.
fn add_yaml_files(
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
            add_yaml_files(&path, parents, paths)?;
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

fn settings(path: &str) -> Result<(Settings, String), String> {
    let text = text(path)?;
    let settings = Settings::from_yaml(&text).map_err(|errors| located(path, &errors))?;
    Ok((settings.with_path(path), text))
}

/// Reads a topology file, or all topology files of a directory, with the texts of the files.
pub fn topology(path: &str) -> Result<(Topology, Vec<String>), String> {
    let texts = yaml_texts(path)?;
    let named = texts.iter().map(|(path, text)| (path, text));
    let topology = Topology::from_yaml_files(named).map_err(|errors| {
        let lines = errors.as_slice().iter().map(|error| match error.path() {
            Some(_) => printable(&error.to_string()),
            None => format!("{path}: {}", printable(&error.to_string())),
        });
        lines.collect::<Vec<_>>().join("\n")
    })?;
    Ok((topology, texts.into_iter().map(|(_, text)| text).collect()))
}

/// A correlator with the files that define it.
#[derive(Debug)]
pub struct Loaded {
    /// The rules and the topology.
    pub correlator: Correlator,
    /// The metadata of the rule files.
    pub files: Vec<RuleFile>,
    /// The texts of the rule files, of the topology files and of the settings file.
    pub texts: Vec<String>,
}

/// Reads the rules, the topology and the settings. The error contains one line for each problem.
pub fn load(paths: &Paths) -> Result<Loaded, String> {
    let topology = paths.topology.as_deref().map(topology).transpose();
    let (rules, topology) = match (rules(paths), topology) {
        (Ok(rules), Ok(topology)) => (rules, topology),
        (rules, topology) => {
            let errors: Vec<String> = [rules.err(), topology.err()]
                .into_iter()
                .flatten()
                .collect();
            return Err(errors.join("\n"));
        }
    };
    let Rules {
        rules,
        files,
        mut texts,
        settings,
    } = rules;
    let (topology, topology_texts) = topology.unzip();
    texts.extend(topology_texts.into_iter().flatten().chain(settings));
    let topology = topology.unwrap_or_default();
    let correlator = Correlator::new(rules, topology).map_err(|errors| {
        let lines = errors.as_slice().iter().map(|error| {
            let rule = error.rule();
            let mut files = files.iter();
            let file = files.find(|file| file.rules().iter().any(|id| Some(id.as_str()) == rule));
            format!(
                "{}: {error}",
                file.map_or(paths.rules.as_str(), RuleFile::path)
            )
        });
        lines.collect::<Vec<_>>().join("\n")
    })?;
    Ok(Loaded {
        correlator,
        files,
        texts,
    })
}

/// Replaces characters that change the display of the other text, such as line breaks and
/// terminal commands, by their escaped form.
pub fn printable(text: &str) -> String {
    let changes_display = |c: char| {
        let is_separator = matches!(c, '\u{2028}' | '\u{2029}');
        let is_direction = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        c.is_control() || is_separator || is_direction
    };
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        if changes_display(c) {
            result.extend(c.escape_default());
        } else {
            result.push(c);
        }
    }
    result
}

/// Adds the path to each error.
fn located<E: Display>(path: &str, errors: &Errors<E>) -> String {
    let lines = errors.as_slice().iter().map(|error| {
        let error = printable(&error.to_string());
        match error.strip_prefix("line ") {
            Some(error) => format!("{path}:{error}"),
            None => format!("{path}: {error}"),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}
