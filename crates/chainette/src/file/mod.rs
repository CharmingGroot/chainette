mod format;
mod settings;

pub use settings::Settings;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::mem::discriminant;

use serde::Deserialize;

use crate::{
    Errors, Exception, Field, Functions, LinkEnd, Rule, RuleError, RuleProblem, RuleSet, Setting,
    Topology, TopologyError,
};
use format::{Applied, GroupType, RuleItem, RulesFile, TopologyFile, TopologyPositions};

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
        read_rules(&[(None, text)], functions, &Settings::new()).map(|(rules, _)| rules)
    }

    /// Reads and validates rules from several texts in YAML format, such as the
    /// files of a directory. Each text has a path, which is used in errors and in
    /// the returned [`RuleFile`]s.
    ///
    /// The rule set is identical to the rule set of one text with the content of all
    /// texts. The order of the texts has no effect.
    ///
    /// ```
    /// use chainette::{Functions, RuleSet};
    ///
    /// let shared = "
    /// meta: { name: Shared settings, owner: platform }
    /// ignore: [{ same: customer, values: [guest] }]
    /// ";
    /// let refunds = "
    /// rules:
    ///   - id: repeated-refunds
    ///     events: [{ as: r, kind: refund, count: { gte: 3 }, span: 1d }]
    ///     relate: [{ same: customer, of: [r] }]
    ///     emit: { kind: refund_series, entity: r }
    /// ";
    /// let texts = [("shared.yaml", shared), ("refunds.yaml", refunds)];
    /// let (rules, files) = RuleSet::from_yaml_files(texts, Functions::new())?;
    /// assert_eq!(rules.rules().len(), 1);
    /// assert_eq!(files[0].owner(), Some("platform"));
    /// assert_eq!(files[1].rules(), ["repeated-refunds"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml_files<P: Into<String>, T: AsRef<str>>(
        texts: impl IntoIterator<Item = (P, T)>,
        functions: Functions,
    ) -> Result<(Self, Vec<RuleFile>), Errors<FileError>> {
        Self::from_yaml_files_with(texts, functions, &Settings::new())
    }

    /// Reads and validates rules as [`RuleSet::from_yaml_files`] and replaces the default
    /// values of the settings. [`RuleSet::settings`] returns the applied values.
    ///
    /// ```
    /// use chainette::{Functions, RuleSet, Settings, TimeSpan};
    ///
    /// let jobs = "
    /// settings: { job_limit: 5m }
    /// rules:
    ///   - id: long-job
    ///     events: [{ as: start, kind: job_started }, { as: end, kind: job_finished, count: 0 }]
    ///     relate: [{ same: job, of: [start, end] }]
    ///     time: [{ from: start, to: end, max: $job_limit }]
    ///     emit: { kind: long_job, entity: start }
    /// ";
    /// let settings = Settings::new().with("job_limit", TimeSpan::from_mins(7));
    /// let texts = [("jobs.yaml", jobs)];
    /// let (rules, files) = RuleSet::from_yaml_files_with(texts, Functions::new(), &settings)?;
    /// assert_eq!(rules.settings()["job_limit"].to_string(), "7m");
    /// assert_eq!(files[0].settings()["job_limit"].to_string(), "5m");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml_files_with<P: Into<String>, T: AsRef<str>>(
        texts: impl IntoIterator<Item = (P, T)>,
        functions: Functions,
        settings: &Settings,
    ) -> Result<(Self, Vec<RuleFile>), Errors<FileError>> {
        let texts: Vec<(String, T)> = texts
            .into_iter()
            .map(|(path, text)| (path.into(), text))
            .collect();
        let texts: Vec<(Option<&str>, &str)> = texts
            .iter()
            .map(|(path, text)| (Some(path.as_str()), text.as_ref()))
            .collect();
        read_rules(&texts, functions, settings)
    }
}

/// The metadata, the settings and the rules of a rule file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFile {
    path: String,
    name: Option<String>,
    description: Option<String>,
    owner: Option<String>,
    rules: Vec<String>,
    disabled: Vec<String>,
    exceptions: usize,
    settings: BTreeMap<String, Setting>,
}

impl RuleFile {
    /// Returns the path of the file.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the name in `meta`.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the description in `meta`.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Returns the owner in `meta`.
    pub fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }

    /// Returns the settings that the file defines, with their default values.
    pub fn settings(&self) -> &BTreeMap<String, Setting> {
        &self.settings
    }

    /// Returns the ids of the rules in the order of the file.
    pub fn rules(&self) -> &[String] {
        &self.rules
    }

    /// Returns the ids of the disabled rules in the order of the file. [`RuleFile::rules`] also
    /// contains these ids.
    pub fn disabled(&self) -> &[String] {
        &self.disabled
    }

    /// Returns the number of exceptions.
    pub fn exceptions(&self) -> usize {
        self.exceptions
    }
}

/// The position of an entry in the texts of a rule set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    file: usize,
    line: u64,
}

/// The errors of several texts with their positions.
struct Found<'a> {
    texts: &'a [(Option<&'a str>, &'a str)],
    settings: &'a Settings,
    errors: Vec<(Option<Position>, FileError)>,
}

impl<'a> Found<'a> {
    fn path(&self, file: usize) -> Option<&'a str> {
        self.texts.get(file).and_then(|(path, _)| *path)
    }

    /// Adds an error in the values that replace the default values.
    fn add_to_settings(&mut self, line: Option<u64>, problem: FileProblem) {
        let at = Position {
            file: self.texts.len(),
            line: line.unwrap_or_default(),
        };
        let error = FileError {
            path: self.settings.path.clone(),
            line,
            problem,
        };
        self.errors.push((Some(at), error));
    }

    fn add(&mut self, at: Option<Position>, problem: FileProblem) {
        let only = (self.texts.len() == 1).then_some(0);
        let file = at.map(|at| at.file).or(only);
        let error = FileError {
            path: file.and_then(|file| self.path(file)).map(str::to_owned),
            line: at.map(|at| at.line),
            problem,
        };
        self.errors.push((at, error));
    }

    fn contains(&self, error: &RuleError) -> bool {
        let mut found = self.errors.iter().map(|(_, found)| &found.problem);
        found.any(|problem| matches!(problem, FileProblem::Rule(rule) if rule == error))
    }

    fn check(mut self) -> Result<(), Errors<FileError>> {
        self.errors.sort_by_key(|(at, _)| *at);
        Errors::check(self.errors.into_iter().map(|(_, error)| error).collect())
    }
}

/// Reads one rule set from texts with their paths.
fn read_rules(
    texts: &[(Option<&str>, &str)],
    functions: Functions,
    settings: &Settings,
) -> Result<(RuleSet, Vec<RuleFile>), Errors<FileError>> {
    let read_files: Vec<RulesFile> = read_all(texts)?;

    let mut found = Found {
        texts,
        settings,
        errors: Vec::new(),
    };
    let defined = apply_settings(&read_files, &mut found);
    let mut applied = Applied {
        values: defined
            .iter()
            .map(|(name, (value, _))| (name.clone(), *value))
            .collect(),
        used: BTreeSet::new(),
    };
    let mut rules = RuleSet::builder().functions(functions.clone());
    let mut files = Vec::new();
    let mut ignored = Vec::new();
    let mut exceptions: Vec<(Exception, Position)> = Vec::new();
    let mut weights: Vec<(String, Position)> = Vec::new();
    let mut positions: BTreeMap<String, Position> = BTreeMap::new();
    for (index, file) in read_files.into_iter().enumerate() {
        for kind in file.context {
            rules = rules.context(kind);
        }
        for mut entry in file.ignore {
            let at = Position {
                file: index,
                line: entry.referenced.line(),
            };
            let field = entry.value.field().clone();
            if entry.value.is_empty() {
                found.add(Some(at), FileProblem::EmptyIgnore(field.clone()));
            }
            ignored.push((field, entry.value.has_number(), at));
            let above = entry.value.above(&mut applied);
            for problem in above.as_ref().err().into_iter().flatten() {
                found.add(Some(at), problem.clone());
            }
            rules = entry.value.add_to(rules, above.unwrap_or_default());
        }
        let of_file = file.exceptions.len();
        for entry in file.exceptions {
            let at = Position {
                file: index,
                line: entry.referenced.line(),
            };
            for key in entry.value.empty_keys() {
                found.add(Some(at), FileProblem::EmptyException(key));
            }
            let exception = entry.value.into_exception();
            exceptions.push((exception.clone(), at));
            rules = rules.exception(exception);
        }
        for entry in file.weights {
            let at = Position {
                file: index,
                line: entry.referenced.line(),
            };
            match entry.value.into_weights(&mut applied) {
                Ok(of_entry) => {
                    for (kind, weight) in of_entry {
                        weights.push((kind.clone(), at));
                        rules = rules.weight(kind, weight);
                    }
                }
                Err(problems) => {
                    for problem in problems {
                        found.add(Some(at), problem);
                    }
                }
            }
        }
        let mut ids = Vec::new();
        let mut disabled = Vec::new();
        let mut entries = Vec::new();
        let mut groups: Vec<(GroupType, Vec<Rule>)> = Vec::new();
        for item in file.rules {
            let line = item.referenced.line();
            match item.value {
                RuleItem::Rule(entry) => entries.push((line, *entry, None)),
                RuleItem::Group(group_type, group) => {
                    let of_group = group.into_iter();
                    entries.extend(
                        of_group.map(|entry| {
                            (entry.referenced.line(), entry.value, Some(groups.len()))
                        }),
                    );
                    groups.push((group_type, Vec::new()));
                }
            }
        }
        for (line, entry, group) in entries {
            let at = Position { file: index, line };
            let id = entry.id.clone();
            match entry.into_rule(&mut applied) {
                Ok(rule) => {
                    if !rule.is_enabled() {
                        disabled.push(id.clone());
                    }
                    let alone = RuleSet::builder().functions(functions.clone());
                    let alone = match group {
                        Some(group) => groups[group].0.add(alone, vec![rule.clone()]),
                        None => alone.rule(rule.clone()),
                    };
                    if let Err(errors) = alone.build() {
                        for error in errors {
                            found.add(Some(at), FileProblem::Rule(error));
                        }
                    }
                    match group {
                        Some(group) => groups[group].1.push(rule),
                        None => rules = rules.rule(rule),
                    }
                }
                Err(problems) => {
                    for problem in problems {
                        found.add(Some(at), problem);
                    }
                }
            }
            if let Some(&first) = positions.get(&id) {
                let path = found.path(first.file);
                let problem = match path.filter(|_| first.file != index) {
                    Some(path) => FileProblem::DuplicateRule {
                        rule: id.clone(),
                        path: path.to_owned(),
                        line: first.line,
                    },
                    None => FileProblem::Rule(RuleError::duplicate(id.clone())),
                };
                found.add(Some(at), problem);
            } else {
                positions.insert(id.clone(), at);
            }
            ids.push(id);
        }
        for (group_type, group) in groups {
            rules = group_type.add(rules, group);
        }
        files.push(RuleFile {
            path: found.path(index).unwrap_or_default().to_owned(),
            name: file.meta.name,
            description: file.meta.description,
            owner: file.meta.owner,
            rules: ids,
            disabled,
            exceptions: of_file,
            settings: file
                .settings
                .into_iter()
                .map(|(name, setting)| (name, setting.value))
                .collect(),
        });
    }
    for (name, (_, at)) in &defined {
        if !applied.used.contains(name) {
            found.add(Some(*at), FileProblem::UnusedSetting(name.clone()));
        }
    }
    if positions.is_empty() {
        found.add(None, FileProblem::NoRules);
    }

    let built = rules.build();
    for error in built.as_ref().err().into_iter().flat_map(Errors::as_slice) {
        if found.contains(error) {
            continue;
        }
        let problem = FileProblem::Rule(error.clone());
        match error.problem() {
            RuleProblem::DuplicateId => {}
            RuleProblem::UnusedIgnore(field) => {
                let of_field = ignored.iter().filter(|(of, ..)| of == field);
                for &(_, _, at) in of_field {
                    found.add(Some(at), problem.clone());
                }
            }
            RuleProblem::IgnoredNumber(field) => {
                let numbers = ignored
                    .iter()
                    .filter(|(of, has_number, _)| of == field && *has_number);
                for &(_, _, at) in numbers {
                    found.add(Some(at), problem.clone());
                }
            }
            RuleProblem::InvalidWeight(kind)
            | RuleProblem::DuplicateWeight(kind)
            | RuleProblem::UnusedWeight(kind) => {
                let mut of_kind = weights.iter().rev().filter(|(of, _)| of == kind);
                found.add(of_kind.next().map(|&(_, at)| at), problem);
            }
            RuleProblem::NoReason
            | RuleProblem::NoCondition(_)
            | RuleProblem::EmptyPeriod(_)
            | RuleProblem::UnknownRule(_) => {
                for (exception, at) in &exceptions {
                    let of_entry = exception.errors(|id| positions.contains_key(id));
                    if of_entry.contains(error) {
                        found.add(Some(*at), problem.clone());
                    }
                }
            }
            RuleProblem::Cycle(ids) => {
                let of_rules: Vec<Position> = ids
                    .iter()
                    .filter_map(|id| positions.get(id).copied())
                    .collect();
                let one_file = of_rules.windows(2).all(|two| two[0].file == two[1].file);
                let path = |at: &Position| found.path(at.file).unwrap_or_default().to_owned();
                let problem = if one_file {
                    problem
                } else {
                    FileProblem::Cycle(ids.iter().cloned().zip(of_rules.iter().map(path)).collect())
                };
                found.add(of_rules.first().copied(), problem);
            }
            _ => {
                let at = error.rule().and_then(|id| positions.get(id)).copied();
                found.add(at, problem);
            }
        }
    }
    found.check()?;
    let mut rules = built.unwrap_or_default();
    rules.settings = applied.values;
    Ok((rules, files))
}

/// Returns the applied value of each setting, with the position of its definition.
fn apply_settings(
    files: &[RulesFile],
    found: &mut Found<'_>,
) -> BTreeMap<String, (Setting, Position)> {
    let mut defined: BTreeMap<String, (Setting, Position)> = BTreeMap::new();
    for (file, content) in files.iter().enumerate() {
        for (name, setting) in &content.settings {
            let at = Position {
                file,
                line: setting.referenced.line(),
            };
            if !settings::is_name(name) {
                found.add(Some(at), FileProblem::SettingName(name.clone()));
            }
            if let Some((_, first)) = defined.get(name) {
                let problem = FileProblem::DuplicateSetting {
                    setting: name.clone(),
                    path: found.path(first.file).unwrap_or_default().to_owned(),
                    line: first.line,
                };
                found.add(Some(at), problem);
                continue;
            }
            defined.insert(name.clone(), (setting.value, at));
        }
    }
    let settings = found.settings;
    for (name, &(value, line)) in &settings.values {
        let setting = name.clone();
        let problem = match defined.get_mut(name) {
            None => FileProblem::UnknownSetting(setting),
            Some((default, _)) if discriminant(default) != discriminant(&value) => {
                FileProblem::SettingType {
                    setting,
                    value,
                    default: *default,
                }
            }
            Some((applied, _)) => {
                *applied = value;
                continue;
            }
        };
        found.add_to_settings(line, problem);
    }
    defined
}

impl Topology {
    /// Reads and validates a topology in YAML format. The [reference] describes
    /// the file format.
    ///
    /// [reference]: https://github.com/CharmingGroot/chainette/blob/main/docs/RULES.md
    pub fn from_yaml(text: &str) -> Result<Self, Errors<FileError>> {
        read_topology(&[(None, text)])
    }

    /// Reads and validates a topology from several texts in YAML format, such as the files of
    /// a directory. Each text has a path, which is used in errors.
    ///
    /// The topology contains the links, the groups and the other entries of all texts. The
    /// order of the texts has no effect.
    ///
    /// ```
    /// use chainette::Topology;
    ///
    /// let services = "links: [[web, uses, db]]";
    /// let sites = "groups: { site: { north: [web, db] } }";
    /// let topology = Topology::from_yaml_files([("services.yaml", services), ("sites.yaml", sites)])?;
    /// assert_eq!(topology.linked("web", "uses", 1), ["db"]);
    /// assert!(topology.groups_of("db", "site").eq(["north"]));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml_files<P: AsRef<str>, T: AsRef<str>>(
        texts: impl IntoIterator<Item = (P, T)>,
    ) -> Result<Self, Errors<FileError>> {
        let texts: Vec<(P, T)> = texts.into_iter().collect();
        let texts: Vec<(Option<&str>, &str)> = texts
            .iter()
            .map(|(path, text)| (Some(path.as_ref()), text.as_ref()))
            .collect();
        read_topology(&texts)
    }
}

/// Reads one topology from texts with their paths.
fn read_topology(texts: &[(Option<&str>, &str)]) -> Result<Topology, Errors<FileError>> {
    let files: Vec<TopologyFile> = read_all(texts)?;
    let path = |file: usize| texts[file].0.map(str::to_owned);
    let mut conflicts = Vec::new();
    let mut dependent: BTreeMap<&str, (LinkEnd, Position)> = BTreeMap::new();
    let mut topology = Topology::builder();
    for (file, content) in files.iter().enumerate() {
        for (kind, end, line) in content.dependent() {
            let &mut (first, at) = dependent
                .entry(kind)
                .or_insert((end, Position { file, line }));
            if first != end {
                conflicts.push(FileError {
                    path: path(file),
                    line: Some(line),
                    problem: FileProblem::ConflictingDependent {
                        kind: kind.to_owned(),
                        path: path(at.file).unwrap_or_default(),
                        line: at.line,
                    },
                });
            }
        }
        topology = content.add_to(topology);
    }
    Errors::check(conflicts)?;
    topology.build().map_err(|errors| {
        let positions = TopologyPositions::new(&files);
        errors.map(|error| {
            let (file, line) = positions.of(&error);
            FileError {
                path: file.and_then(path),
                line,
                problem: FileProblem::Topology(error),
            }
        })
    })
}

/// Reads each text. The errors of all texts are returned together.
fn read_all<'de, T: Deserialize<'de>>(
    texts: &[(Option<&str>, &'de str)],
) -> Result<Vec<T>, Errors<FileError>> {
    let mut files = Vec::new();
    let mut invalid = Vec::new();
    for &(path, text) in texts {
        match read(text) {
            Ok(file) => files.push(file),
            Err(errors) => invalid.extend(errors.into_iter().map(|error| FileError {
                path: path.map(str::to_owned),
                ..error
            })),
        }
    }
    Errors::check(invalid)?;
    Ok(files)
}

/// The limits for the size of one text.
#[derive(Clone, Copy)]
struct SizeLimit {
    /// The largest number of keys, values, lists and mappings.
    values: usize,
    /// The largest size of all keys and values.
    mebibytes: usize,
}

const SIZE_LIMIT: SizeLimit = SizeLimit {
    values: 2_000_000,
    mebibytes: 64,
};

fn read<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, Errors<FileError>> {
    read_up_to(SIZE_LIMIT, text)
}

fn read_up_to<'de, T: Deserialize<'de>>(
    limit: SizeLimit,
    text: &'de str,
) -> Result<T, Errors<FileError>> {
    let options = serde_saphyr::options! {
        budget: serde_saphyr::budget! {
            max_nodes: limit.values,
            max_events: limit.values.saturating_mul(3).saturating_add(10),
            max_total_scalar_bytes: limit.mebibytes << 20,
        },
    };
    serde_saphyr::from_str_with_options(text, options).map_err(|error| {
        let error = error.without_snippet();
        let location = error.location();
        let scalar = location.map(|at| scalar_at(text, at.line(), at.column()));
        let message =
            too_large(error, limit).unwrap_or_else(|| message(error, scalar.unwrap_or_default()));
        Errors::one(FileError {
            path: None,
            line: location.map(|at| at.line()),
            problem: FileProblem::Yaml(message),
        })
    })
}

/// Returns the description of the error if the text exceeds the limit.
fn too_large(error: &serde_saphyr::Error, limit: SizeLimit) -> Option<String> {
    use serde_saphyr::{Error, budget::BudgetBreach};

    let Error::Budget { breach, .. } = error else {
        return None;
    };
    let content = match breach {
        BudgetBreach::Nodes { .. } | BudgetBreach::Events { .. } => {
            format!("{} keys and values", limit.values)
        }
        BudgetBreach::ScalarBytes { .. } => format!("{} MiB of text", limit.mebibytes),
        _ => return None,
    };
    Some(format!(
        "the file is too large, because it contains more than {content}. The content can be \
         divided into several files"
    ))
}

/// Returns the description of a YAML error. `scalar` is the text at its position.
fn message(error: &serde_saphyr::Error, scalar: &str) -> String {
    use serde_saphyr::Error;

    let expected = match error {
        Error::DuplicateMappingKey { key: Some(key), .. } => {
            return format!("the key `{key}` is given twice");
        }
        Error::NullIntoString { .. } => return "expected a text, found no value".to_owned(),
        Error::Unexpected { expected, .. } => match *expected {
            "sequence start" => return "expected a list".to_owned(),
            "mapping start" => return "expected keys with values".to_owned(),
            "string scalar" => return "expected a text".to_owned(),
            _ => None,
        },
        Error::InvalidScalar { ty: "u32", .. } => Some(format::WHOLE_NUMBER),
        Error::NonFiniteFloat { .. } => Some(format::NUMBER),
        _ => None,
    };
    let message = error.to_string();
    let position = error
        .location()
        .map(|at| format!(" at line {}, column {}", at.line(), at.column()));
    let message = position
        .and_then(|position| message.strip_suffix(&position))
        .unwrap_or(&message);
    let mut scalars = format::EXPECTED.into_iter();
    let expected = expected.or_else(|| scalars.find(|expected| *expected == message));
    if let Some(expected) = expected {
        return match scalar {
            "" => format!("expected {expected}, found no value"),
            _ => format!("expected {expected}, found `{scalar}`"),
        };
    }
    let terms = [
        ("unknown field ", "unknown key "),
        ("missing field ", "missing key "),
        ("unknown variant ", "unknown value "),
    ];
    let mut terms = terms.iter();
    let replaced =
        terms.find_map(|(from, to)| Some(format!("{to}{}", message.strip_prefix(from)?)));
    replaced.unwrap_or_else(|| message.to_owned())
}

/// Returns the text from this position to the end of the value.
fn scalar_at(text: &str, line: u64, column: u64) -> &str {
    let index = |number: u64| usize::try_from(number).ok()?.checked_sub(1);
    let line = index(line).and_then(|line| text.lines().nth(line));
    let rest = line.zip(index(column)).and_then(|(line, column)| {
        let (start, _) = line.char_indices().nth(column)?;
        line.get(start..)
    });
    let rest = rest.unwrap_or_default();
    let quoted = rest.strip_prefix(['"', '\'']).and_then(|inner| {
        let end = inner.find(&rest[..1])?;
        rest.get(..end + 2)
    });
    let end = rest.find([',', '}', ']', '#', ':']).unwrap_or(rest.len());
    quoted.unwrap_or_else(|| rest[..end].trim())
}

/// An error in a rule or topology file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    path: Option<String>,
    line: Option<u64>,
    problem: FileProblem,
}

impl FileError {
    /// Returns the path of the text, if the texts have paths and the error refers to
    /// one of them.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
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
        match (&self.path, self.line) {
            (Some(path), Some(line)) => write!(f, "{path}:{line}: ")?,
            (Some(path), None) => write!(f, "{path}: ")?,
            (None, Some(line)) => write!(f, "line {line}: ")?,
            (None, None) => {}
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
    /// `valid` of the rule has neither `from` nor `until`.
    PeriodWithoutLimit(String),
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
    /// An entry of `weights` does not have exactly one of `kind` and `kinds`, and exactly one of
    /// `value` and `weight`.
    WeightForm,
    /// An entry of `exceptions` contains this key with an empty list or without a limit.
    EmptyException(&'static str),
    /// The name of a setting contains a character other than letters, digits, `_` and `-`.
    SettingName(String),
    /// Another file defines the setting.
    DuplicateSetting {
        /// The name of the setting.
        setting: String,
        /// The path of the other file.
        path: String,
        /// The line of the setting in the other file.
        line: u64,
    },
    /// No entry refers to the setting.
    UnusedSetting(String),
    /// An entry refers to a setting that is not defined.
    UndefinedSetting {
        /// The rule. The field is `None` for an entry of `ignore` or `weights`.
        rule: Option<String>,
        /// The name of the setting.
        setting: String,
    },
    /// An entry requires a different type than the setting has.
    SettingValue {
        /// The rule. The field is `None` for an entry of `ignore` or `weights`.
        rule: Option<String>,
        /// The name of the setting.
        setting: String,
        /// The applied value.
        value: Setting,
        /// The values that the entry accepts.
        expected: &'static str,
    },
    /// The given [`Settings`] contain a name that the rule files do not define.
    UnknownSetting(String),
    /// The given value has a different type than the default value.
    SettingType {
        /// The name of the setting.
        setting: String,
        /// The given value.
        value: Setting,
        /// The default value.
        default: Setting,
    },
    /// The files contain no rule.
    NoRules,
    /// Another file contains a rule with the same id.
    DuplicateRule {
        /// The rule.
        rule: String,
        /// The path of the other file.
        path: String,
        /// The line of the rule in the other file.
        line: u64,
    },
    /// Rules of several files depend on each other in a cycle. The variant contains
    /// the ids and the paths of the files in the order of dependency.
    Cycle(Vec<(String, String)>),
    /// A rule is invalid.
    Rule(RuleError),
    /// Another file defines a different dependent entity for the link kind.
    ConflictingDependent {
        /// The kind of the links.
        kind: String,
        /// The path of the other file.
        path: String,
        /// The line of the link kind in the other file.
        line: u64,
    },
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
            Self::PeriodWithoutLimit(rule) => {
                write!(f, "rule `{rule}`: `valid` has neither `from` nor `until`")
            }
            Self::RelationForm(rule) => write!(
                f,
                "rule `{rule}`: a relation has `same`, `different`, `shared` or `function` with a \
                 list in `of`, `value` or `sum` with one name in `of`, one of `gt`, `gte`, `lt` \
                 or `lte` and optionally a tolerance, or `linked` or `cut_off` with `from` and `to`"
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
            Self::WeightForm => f.write_str(
                "an entry of `weights` requires `kind` or `kinds`, and `value` or `weight`",
            ),
            Self::EmptyException(key) => {
                write!(f, "`{key}` of an exception contains no value")
            }
            Self::SettingName(setting) => write!(
                f,
                "the name of the setting `{setting}` can only contain letters, digits, `_` and `-`"
            ),
            Self::DuplicateSetting {
                setting,
                path,
                line,
            } => write!(
                f,
                "the setting `{setting}` is already defined at {path}:{line}"
            ),
            Self::UnusedSetting(setting) => write!(f, "the setting `{setting}` is not used"),
            Self::UndefinedSetting { rule, setting } => {
                write_rule(f, rule.as_deref())?;
                write!(f, "the setting `{setting}` is not defined")
            }
            Self::SettingValue {
                rule,
                setting,
                value,
                expected,
            } => {
                write_rule(f, rule.as_deref())?;
                write!(f, "the setting `{setting}` is {value}, expected {expected}")
            }
            Self::UnknownSetting(setting) => {
                write!(f, "the rule files do not define the setting `{setting}`")
            }
            Self::SettingType {
                setting,
                value,
                default,
            } => {
                let expected = match default {
                    Setting::Time(_) => "time",
                    Setting::Number(_) => "number",
                };
                write!(
                    f,
                    "the setting `{setting}` is {value}, expected a {expected} such as the \
                     default value {default}"
                )
            }
            Self::NoRules => f.write_str("no rule is defined"),
            Self::DuplicateRule { rule, path, line } => write!(
                f,
                "rule `{rule}`: another rule has the same id at {path}:{line}"
            ),
            Self::Cycle(rules) => {
                f.write_str("circular dependency between rules: ")?;
                for (rule, path) in rules {
                    write!(f, "`{rule}` in {path} uses ")?;
                }
                match rules.first() {
                    Some((first, _)) => write!(f, "`{first}`"),
                    None => Ok(()),
                }
            }
            Self::Rule(error) => write!(f, "{error}"),
            Self::ConflictingDependent { kind, path, line } => write!(
                f,
                "the kind `{kind}` has a different dependent entity at {path}:{line}"
            ),
            Self::Topology(error) => write!(f, "{error}"),
        }
    }
}

fn write_rule(f: &mut fmt::Formatter<'_>, rule: Option<&str>) -> fmt::Result {
    rule.map_or(Ok(()), |rule| write!(f, "rule `{rule}`: "))
}

#[cfg(test)]
mod tests {
    use serde::de::IgnoredAny;

    use super::*;

    #[test]
    fn the_size_of_a_file_is_limited() {
        let limit = SizeLimit {
            values: 1000,
            mebibytes: 1,
        };
        let read = |text: String| read_up_to::<Vec<IgnoredAny>>(limit, &text).map(|_| ());
        let list = |values: usize| "- a\n".repeat(values);
        assert_eq!(read(list(999)), Ok(()));
        let expected = "line 1000: the file is too large, because it contains more than 1000 keys \
                        and values. The content can be divided into several files";
        assert_eq!(read(list(1000)).unwrap_err().to_string(), expected);
        let empty = "- []\n".repeat(999);
        assert_eq!(read(empty), Ok(()));

        let text = |bytes: usize| format!("- a\n- {}\n", "b".repeat(bytes - 1));
        assert_eq!(read(text(1 << 20)), Ok(()));
        let expected = "line 2: the file is too large, because it contains more than 1 MiB of \
                        text. The content can be divided into several files";
        assert_eq!(read(text((1 << 20) + 1)).unwrap_err().to_string(), expected);
    }
}
