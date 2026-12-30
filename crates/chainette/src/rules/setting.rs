use std::fmt;

use crate::{Number, TimeSpan};

/// The value of a setting in a rule file, such as `job_limit: 5m`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Setting {
    /// A time.
    Time(TimeSpan),
    /// A number.
    Number(Number),
}

impl From<TimeSpan> for Setting {
    fn from(time: TimeSpan) -> Self {
        Self::Time(time)
    }
}

impl From<Number> for Setting {
    fn from(number: Number) -> Self {
        Self::Number(number)
    }
}

/// Formats the value as in a rule file. A time has the largest unit that requires no
/// second unit, such as `90m`.
impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let time = match self {
            Self::Time(time) => time.as_millis(),
            Self::Number(number) => return write!(f, "{}", number.get()),
        };
        let units = [
            ("d", 86_400_000),
            ("h", 3_600_000),
            ("m", 60_000),
            ("s", 1_000),
        ];
        let mut units = units.into_iter().filter(|_| time != 0);
        let unit = units.find(|(_, millis)| time % millis == 0);
        match unit {
            Some((unit, millis)) => write!(f, "{}{unit}", time / millis),
            None if time == 0 => f.write_str("0s"),
            None => write!(f, "{time}ms"),
        }
    }
}
