//! Parts that the `chainette` command and the HTTP service `chainette-server` have in common.
//!
//! Applications use the crate [`chainette`]. This crate can change in any release.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod evaluation;
pub mod files;
