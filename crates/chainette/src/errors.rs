use std::error::Error;
use std::fmt;

/// A non-empty list of the errors found in one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Errors<E>(Vec<E>);

impl<E> Errors<E> {
    pub(crate) fn check(errors: Vec<E>) -> Result<(), Self> {
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Self(errors))
        }
    }

    #[cfg(feature = "yaml")]
    pub(crate) fn one(error: E) -> Self {
        Self(vec![error])
    }

    #[cfg(feature = "yaml")]
    pub(crate) fn map<F>(self, change: impl FnMut(E) -> F) -> Errors<F> {
        Errors(self.0.into_iter().map(change).collect())
    }

    /// Returns the errors in the order of detection.
    pub fn as_slice(&self) -> &[E] {
        &self.0
    }
}

impl<E> IntoIterator for Errors<E> {
    type Item = E;
    type IntoIter = std::vec::IntoIter<E>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<E: fmt::Display> fmt::Display for Errors<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, error) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{error}")?;
        }
        Ok(())
    }
}

impl<E: Error> Error for Errors<E> {}
