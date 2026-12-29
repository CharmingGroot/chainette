use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use chainette::{Event, EventError, EventFile, EventFileError, Timestamp};
use chainette_cli::evaluation::latest_time;
use chainette_cli::files::{bytes, printable};

/// The maximum number of errors that are printed for an event file.
const MAX_ERRORS: usize = 100;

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
    file: EventFile,
}

impl Events {
    pub fn read(path: &str) -> Result<Self, String> {
        Ok(Self {
            path: path.to_owned(),
            file: EventFile::from_json(&bytes(path)?),
        })
    }

    pub fn events(&self) -> &[Event] {
        self.file.events()
    }

    /// Returns the time of the latest event. An event in the future is an error.
    pub fn latest_time(&self) -> Result<Timestamp, String> {
        latest_time(&self.file, SystemTime::now()).map_err(|event| {
            printable(&format!(
                "{}:{}: {event}. Correct the event, or set `--as-of` to the time up to which the \
                 events are complete",
                self.path, event.line
            ))
        })
    }

    /// Returns an error if a line contains no event.
    pub fn require_readable(&self) -> Result<(), String> {
        if self.file.unreadable().is_empty() {
            return Ok(());
        }
        Err(self.errors(&[]))
    }

    /// Returns the errors of the unreadable lines and the given errors in the order of
    /// the lines.
    pub fn errors(&self, errors: &[EventError]) -> String {
        let lines = self.file.errors(errors);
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
        let lines = self.file.errors(errors);
        let lines: BTreeSet<usize> = lines.iter().map(EventFileError::line).collect();
        lines.len()
    }
}
