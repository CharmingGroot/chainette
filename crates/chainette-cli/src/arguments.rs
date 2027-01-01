use std::ffi::OsString;
use std::num::NonZeroUsize;

use chainette::Timestamp;
use chainette_cli::files::Paths;

pub const USAGE: &str = "\
Usage: chainette check --rules <path> [--topology <path>] [--settings <file>]
       chainette run --rules <path> [options] [events]
       chainette test --rules <path> [options] <events> <expected>
       chainette explain --rules <path> [options] <events> [id]...
       chainette explain --rules <path> [options] --result <id> <events>
       chainette diff [--json] <previous> <current>
       chainette impact --topology <path> [--json] <entity>...

Commands:
  check    Validate the rules, the topology and the settings
  run      Apply the rules to the events and print the result
  test     Compare the result with an expected result
  explain  Print the conditions of the rules for the events with the given ids,
           up to the first failed condition, or the conditions of one result
  diff     Print the differences between the reports of two evaluations
  impact   Print the entities that a failure of each given entity affects

Files:
  events    One JSON object per line. `-` reads the standard input, which is the
            default for `run`
  expected  YAML or JSON with the keys of the output of `run --json`. Only the
            given keys are compared
  previous, current
            Outputs of `run --json`

Options:
  --rules <path>      Rule file, or directory with rule files in YAML
  --topology <path>   Topology file with links and groups, or directory with
                      topology files in YAML
  --settings <file>   File with values that replace the default values of the
                      settings in the rule files
  --as-of <time>      Time up to which the events are complete, such as
                      2026-01-05T10:00:00Z. The default is `as_of` of the
                      expected result, or the time of the latest event
  --max-comparisons <number>
                      Skip each rule that requires more comparisons. The default
                      is 1000000
  --threads <number>  Number of threads that evaluate the rules. It has no effect
                      on the result. The default is the number of processors
  --skip-invalid      Exclude invalid lines and events from `run` and `explain`,
                      and print them to the standard error
  --fail-on-skipped-rules
                      Return the exit status 4 if `run` or `explain` skips a rule.
                      The result is printed as without the option
  --json              Print the result of `run`, `explain`, `diff` or `impact`
                      as JSON
  --html <file>       Write the result of `run` to an HTML file
  --rule <id>         Explain only this rule. The default is every rule that
                      selects all given events
  --silent <entity>   Explain whether this entity is a cause without an event
  --result <id>       Explain this created or provisional result with its events
  --help              Print this text
  --version           Print the version

Exit status:
  0  completed
  1  error in a file or in the input
  2  invalid command line
  3  `test` found a difference
  4  a rule was skipped, with `--fail-on-skipped-rules`
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Check,
    Run,
    Test,
    Explain,
    Diff,
    Impact,
}

#[derive(Debug)]
pub struct Arguments {
    pub command: Command,
    pub paths: Paths,
    pub as_of: Option<Timestamp>,
    pub max_comparisons: Option<u64>,
    pub threads: Option<NonZeroUsize>,
    pub skip_invalid: bool,
    pub fail_on_skipped_rules: bool,
    pub json: bool,
    pub html: Option<String>,
    pub rule: Option<String>,
    pub silent: Option<String>,
    pub result: Option<String>,
    /// The files, the ids of events or the entities.
    pub files: Vec<String>,
}

impl Arguments {
    pub fn read(arguments: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut texts = Vec::new();
        for argument in arguments {
            let text = argument.into_string();
            texts.push(text.map_err(|text| format!("`{}` is not UTF-8", text.display()))?);
        }
        let mut read = Self {
            command: Command::Help,
            paths: Paths::default(),
            as_of: None,
            max_comparisons: None,
            threads: None,
            skip_invalid: false,
            fail_on_skipped_rules: false,
            json: false,
            html: None,
            rule: None,
            silent: None,
            result: None,
            files: Vec::new(),
        };
        let mut texts = texts.into_iter();
        let first = texts.next().ok_or("a command is missing")?;
        read.command = match first.as_str() {
            "check" => Command::Check,
            "run" => Command::Run,
            "test" => Command::Test,
            "explain" => Command::Explain,
            "diff" => Command::Diff,
            "impact" => Command::Impact,
            "help" | "--help" | "-h" => return Ok(read),
            "--version" | "-V" => {
                read.command = Command::Version;
                return Ok(read);
            }
            _ => return Err(format!("unknown command `{first}`")),
        };
        let mut rules = None;
        let mut options_end = false;
        while let Some(text) = texts.next() {
            if options_end || text == "-" || !text.starts_with('-') {
                read.files.push(text);
                continue;
            }
            if text == "--" {
                options_end = true;
                continue;
            }
            let (name, joined) = match text.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (text.as_str(), None),
            };
            if matches!(name, "--help" | "-h") {
                read.command = Command::Help;
                return Ok(read);
            }
            if !read.command.accepts(name) {
                return Err(format!("`{first}` does not accept the option `{name}`"));
            }
            if matches!(
                name,
                "--json" | "--skip-invalid" | "--fail-on-skipped-rules"
            ) {
                if joined.is_some() {
                    return Err(format!("`{name}` does not accept a value"));
                }
                match name {
                    "--json" => read.json = true,
                    "--skip-invalid" => read.skip_invalid = true,
                    _ => read.fail_on_skipped_rules = true,
                }
                continue;
            }
            let value = joined.or_else(|| texts.next());
            let value = value.ok_or_else(|| format!("`{name}` requires a value"))?;
            let is_repeated = match name {
                "--rules" => rules.replace(value).is_some(),
                "--topology" => read.paths.topology.replace(value).is_some(),
                "--settings" => read.paths.settings.replace(value).is_some(),
                "--html" => read.html.replace(value).is_some(),
                "--rule" => read.rule.replace(value).is_some(),
                "--silent" => read.silent.replace(value).is_some(),
                "--result" => read.result.replace(value).is_some(),
                "--max-comparisons" => {
                    let number = value.parse().map_err(|_| {
                        format!("`--max-comparisons {value}`: expected a whole number")
                    })?;
                    read.max_comparisons.replace(number).is_some()
                }
                "--threads" => {
                    let number = value.parse().map_err(|_| {
                        format!("`--threads {value}`: expected a whole number greater than 0")
                    })?;
                    read.threads.replace(number).is_some()
                }
                _ => {
                    let time = value.parse();
                    let time = time.map_err(|error| format!("`--as-of {value}`: {error}"))?;
                    read.as_of.replace(time).is_some()
                }
            };
            if is_repeated {
                return Err(format!("`{name}` is given twice"));
            }
        }
        match read.command {
            Command::Diff => {}
            Command::Impact if read.paths.topology.is_none() => {
                return Err("`--topology` is missing".to_owned());
            }
            Command::Impact => {}
            _ => read.paths.rules = rules.ok_or("`--rules` is missing")?,
        }
        read.check_files(&first)?;
        read.check_result()?;
        Ok(read)
    }

    fn check_files(&self, command: &str) -> Result<(), String> {
        let (least, most, files) = match self.command {
            Command::Run => (0, 1, "at most one event file"),
            Command::Test => (2, 2, "an event file and a file with the expected result"),
            Command::Explain => (1, usize::MAX, "an event file"),
            Command::Diff => (2, 2, "a previous and a current report"),
            Command::Impact => (1, usize::MAX, "one or more entities"),
            _ => (0, 0, "no files other than the options"),
        };
        if !(least..=most).contains(&self.files.len()) {
            return Err(format!("`{command}` accepts {files}"));
        }
        let Paths {
            rules,
            topology,
            settings,
        } = &self.paths;
        let named = [Some(rules), topology.as_ref(), settings.as_ref()];
        let paths = match self.command {
            Command::Explain => 1,
            Command::Impact => 0,
            _ => self.files.len(),
        };
        let inputs = named.into_iter().flatten();
        let inputs = inputs.chain(self.files.iter().take(paths));
        let default = usize::from(self.command == Command::Run && self.files.is_empty());
        if inputs.filter(|path| *path == "-").count() + default > 1 {
            return Err("only one file can be read from the standard input".to_owned());
        }
        Ok(())
    }
}

impl Arguments {
    /// The id of a result determines the rule and the events.
    fn check_result(&self) -> Result<(), String> {
        let other = match self {
            _ if self.result.is_none() => return Ok(()),
            Self { rule: Some(_), .. } => "`--rule`",
            Self {
                silent: Some(_), ..
            } => "`--silent`",
            _ if self.files.len() > 1 => "the ids of events",
            _ => return Ok(()),
        };
        Err(format!("`--result` cannot be combined with {other}"))
    }
}

impl Command {
    fn accepts(self, option: &str) -> bool {
        match option {
            "--topology" => self != Self::Diff,
            "--rules" | "--settings" => !matches!(self, Self::Diff | Self::Impact),
            "--as-of" | "--max-comparisons" | "--threads" => {
                matches!(self, Self::Run | Self::Test | Self::Explain)
            }
            "--html" => self == Self::Run,
            "--json" => matches!(self, Self::Run | Self::Explain | Self::Diff | Self::Impact),
            "--skip-invalid" | "--fail-on-skipped-rules" => {
                matches!(self, Self::Run | Self::Explain)
            }
            "--rule" | "--silent" | "--result" => self == Self::Explain,
            _ => false,
        }
    }
}
