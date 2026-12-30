use std::fmt;

use crate::Timestamp;

/// A period that includes `from` and excludes `until`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Period {
    pub(crate) from: Option<Timestamp>,
    pub(crate) until: Option<Timestamp>,
}

impl Period {
    pub(crate) fn is_limited(self) -> bool {
        self.from.is_some() || self.until.is_some()
    }

    /// Returns `true` if the period ends at or before its start.
    pub(super) fn is_empty(self) -> bool {
        let limits = self.from.zip(self.until);
        limits.is_some_and(|(from, until)| from >= until)
    }

    pub(crate) fn contains(self, at: Timestamp) -> bool {
        self.from.is_none_or(|from| from <= at) && self.until.is_none_or(|until| at < until)
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.from, self.until) {
            (Some(from), Some(until)) => write!(f, "from {from} until {until}"),
            (Some(from), None) => write!(f, "from {from}"),
            (None, Some(until)) => write!(f, "until {until}"),
            (None, None) => f.write_str("without a limit"),
        }
    }
}
