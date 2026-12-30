//! Compiler from Markdown to the Portable Markdown (PMD).
//!
//! [`compile`] reads a Markdown file and gives a PMD file that says the
//! same: the body in the stricter syntax of PMD, the front matter as meta
//! entries, the images embedded, and a style section with its fonts.
#![forbid(unsafe_code)]

mod address;
mod compile;
mod front;
#[cfg(test)]
#[path = "../../pmd-parser/src/growth.rs"]
mod growth;
mod hidden;
mod look;
mod missing;
mod places;
mod read;
mod tidy;
pub mod write;

pub use compile::{Compiled, Error, Load, Origin, Sources, compile};
pub use read::Note;
pub use tidy::tidy;
