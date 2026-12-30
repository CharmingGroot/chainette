use std::collections::BTreeMap;

use serde_saphyr::Spanned;

use super::{FileError, read};
use crate::{Errors, Setting};

/// Values that replace the default values of the settings in rule files.
///
/// The values are passed to
/// [`RuleSet::from_yaml_files_with`](crate::RuleSet::from_yaml_files_with), which verifies that
/// the rule files define each setting with the same type.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub(super) path: Option<String>,
    /// The values with their lines.
    pub(super) values: BTreeMap<String, (Setting, Option<u64>)>,
}

impl Settings {
    /// Creates settings without a value.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the values of settings by name in YAML format. A text without a value is valid.
    ///
    /// ```
    /// use chainette::Settings;
    ///
    /// let settings = Settings::from_yaml("job_limit: 7m\nretries: 3\n")?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_yaml(text: &str) -> Result<Self, Errors<FileError>> {
        let values: Option<BTreeMap<String, Spanned<Setting>>> = read(text)?;
        let values = values.unwrap_or_default().into_iter();
        let values = values.map(|(name, setting)| {
            let line = setting.referenced.line();
            (name, (setting.value, Some(line)))
        });
        Ok(Self {
            path: None,
            values: values.collect(),
        })
    }

    /// Sets the value of a setting.
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Setting>) -> Self {
        self.values.insert(name.into(), (value.into(), None));
        self
    }

    /// Sets the path that errors in these values contain.
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}

/// Returns `true` if a setting can have this name.
pub(super) fn is_name(name: &str) -> bool {
    let is_allowed = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    !name.is_empty() && name.chars().all(is_allowed)
}
