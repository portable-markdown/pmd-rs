//! Compiler from Markdown to the Portable Markdown (PMD).
#![forbid(unsafe_code)]

mod tidy;
pub mod write;

pub use tidy::tidy;
