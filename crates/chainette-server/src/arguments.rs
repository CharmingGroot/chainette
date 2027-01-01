use std::collections::BTreeMap;
use std::ffi::OsString;
use std::net::{Ipv4Addr, SocketAddr};
use std::str::FromStr;
use std::thread;
use std::time::Duration;

use chainette_cli::files::Paths;

pub const USAGE: &str = "\
Usage: chainette-server --rules <name>=<path> [--topology <name>=<path>] [options]

Applies correlation rules to events over HTTP. Each request contains all events of the
evaluation. The service stores no events and no results.

Endpoints:
  POST /v1/run/<name>      Apply the rules with this name to the events in the
                           request body
  POST /v1/explain/<name>  Explain the results for the events in the request body
  POST /v1/check           Validate the rule file in the request body
  POST /v1/diff            Compare the two reports in the request body
  GET /healthz             200 while the process is running
  GET /readyz              200 after all rules have been read

Options:
  --rules <name>=<path>    Rule file, or directory with rule files in YAML. The
                           option can be repeated with other names
  --topology <name>=<path>
                           Topology file, or directory with topology files in
                           YAML, for the rules with this name
  --settings <name>=<file>
                           File with values that replace the default values of
                           the settings in the rules with this name
  --reload <seconds>       Read the files again at this interval. The previous
                           rules remain in use while the files contain an error.
                           By default, the files are read once
  --listen <address>       Address and port. The default is 127.0.0.1:8096
  --max-body-bytes <number>
                           Largest request body. The default is 67108864
  --max-requests <number>  Largest number of simultaneous evaluations, up to 1024.
                           The default is the number of processors
  --max-comparisons <number>
                           Skip each rule that requires more comparisons. The
                           default is 1000000
  --threads <number>       Number of threads that evaluate the rules for each request.
                           It has no effect on the result. The default is 1
  --timeout <seconds>      Time limit of a request. The default is 30
  --help                   Print this text
  --version                Print the version

Exit status:
  0  terminated by a signal
  1  error in a file, or the address is not available
  2  invalid command line
";

const PORT: u16 = 8096;
const MAX_REQUESTS: usize = 1024;

pub enum Action {
    Help,
    Version,
    Serve(Arguments),
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_body_bytes: usize,
    pub max_requests: usize,
    pub max_comparisons: u64,
    pub threads: usize,
    pub timeout: Duration,
}

pub struct Arguments {
    pub rule_sets: BTreeMap<String, Paths>,
    pub listen: SocketAddr,
    pub reload: Option<Duration>,
    pub limits: Limits,
}

impl Arguments {
    pub fn read(arguments: impl IntoIterator<Item = OsString>) -> Result<Action, String> {
        let mut texts = Vec::new();
        for argument in arguments {
            let text = argument.into_string();
            texts.push(text.map_err(|text| format!("`{}` is not UTF-8", text.display()))?);
        }
        let mut rules = BTreeMap::new();
        let mut topologies = BTreeMap::new();
        let mut settings = BTreeMap::new();
        let mut single = BTreeMap::new();
        let mut texts = texts.into_iter();
        while let Some(text) = texts.next() {
            let (option, joined) = match text.split_once('=') {
                Some((option, value)) => (option, Some(value.to_owned())),
                None => (text.as_str(), None),
            };
            match option {
                "--help" | "-h" => return Ok(Action::Help),
                "--version" | "-V" => return Ok(Action::Version),
                "--rules" | "--topology" | "--settings" | "--reload" | "--listen"
                | "--max-body-bytes" | "--max-requests" | "--max-comparisons" | "--threads"
                | "--timeout" => {}
                _ if option.starts_with('-') => return Err(format!("unknown option `{option}`")),
                _ => return Err(format!("unexpected argument `{text}`")),
            }
            let value = joined.or_else(|| texts.next());
            let value = value.ok_or_else(|| format!("`{option}` requires a value"))?;
            let is_repeated = match option {
                "--rules" | "--topology" | "--settings" => {
                    let (name, path) = named(option, &value)?;
                    let paths = match option {
                        "--rules" => &mut rules,
                        "--topology" => &mut topologies,
                        _ => &mut settings,
                    };
                    if paths.insert(name.to_owned(), path.to_owned()).is_some() {
                        return Err(format!("`{option} {name}` is given twice"));
                    }
                    false
                }
                _ => single.insert(option.to_owned(), value).is_some(),
            };
            if is_repeated {
                return Err(format!("`{option}` is given twice"));
            }
        }
        if rules.is_empty() {
            return Err("`--rules` is missing".to_owned());
        }
        let mut rule_sets = BTreeMap::new();
        for (name, rules) in rules {
            let paths = Paths {
                rules,
                topology: topologies.remove(&name),
                settings: settings.remove(&name),
            };
            rule_sets.insert(name, paths);
        }
        for (option, others) in [("--topology", topologies), ("--settings", settings)] {
            if let Some(name) = others.keys().next() {
                return Err(format!("`{option} {name}`: `--rules {name}` is missing"));
            }
        }
        let processors = thread::available_parallelism().map_or(1, usize::from);
        let limits = Limits {
            max_body_bytes: number(&single, "--max-body-bytes", 64 << 20)?,
            max_requests: number(&single, "--max-requests", processors.min(MAX_REQUESTS))?,
            max_comparisons: number(&single, "--max-comparisons", 1_000_000)?,
            threads: number(&single, "--threads", 1)?,
            timeout: Duration::from_secs(number(&single, "--timeout", 30)?),
        };
        if limits.max_requests > MAX_REQUESTS {
            return Err(format!("`--max-requests` is larger than {MAX_REQUESTS}"));
        }
        let reload: u64 = number(&single, "--reload", 0)?;
        let listen = match single.get("--listen") {
            None => SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)),
            Some(text) => text.parse().map_err(|_| {
                format!("`--listen {text}`: expected an IP address with a port, such as 127.0.0.1:{PORT}")
            })?,
        };
        Ok(Action::Serve(Self {
            rule_sets,
            listen,
            reload: (reload > 0).then(|| Duration::from_secs(reload)),
            limits,
        }))
    }
}

/// Returns the name and the path. The name is a part of the URL.
fn named<'a>(option: &str, value: &'a str) -> Result<(&'a str, &'a str), String> {
    let (name, path) = value
        .split_once('=')
        .filter(|(_, path)| !path.is_empty())
        .ok_or_else(|| {
            format!("`{option} {value}`: expected a name and a path, such as web=rules.yaml")
        })?;
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if name.is_empty() || !name.chars().all(is_allowed) || name.chars().all(|c| c == '.') {
        return Err(format!(
            "`{option} {value}`: the name can contain letters, digits, `-`, `_` and `.`"
        ));
    }
    Ok((name, path))
}

/// Returns the value of the option. Zero is an error.
fn number<T>(options: &BTreeMap<String, String>, option: &str, default: T) -> Result<T, String>
where
    T: FromStr + Default + PartialEq,
{
    let Some(text) = options.get(option) else {
        return Ok(default);
    };
    let number = text.parse().ok().filter(|number| *number != T::default());
    number.ok_or_else(|| format!("`{option} {text}`: expected a whole number greater than 0"))
}
