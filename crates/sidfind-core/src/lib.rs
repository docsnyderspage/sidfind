//! Identify which HVSC tune a C64 PRG or VICE snapshot uses.
//!
//! The building blocks (`cpu`, `scan`, `index`, `sid`, `vsf`) are pure; `sync` (feature `sync`)
//! downloads and unpacks HVSC. [`api`] ties them into
//! the workflow shared by the command line tool and the GUI: it never prints and never exits,
//! it reports through return values and an optional [`api::Control`].

pub mod api;
pub mod cpu;
pub mod index;
pub mod opcodes;
pub mod scan;
pub mod sid;
#[cfg(feature = "sync")]
pub mod songlengths;
#[cfg(feature = "sync")]
pub mod sync;
pub mod vsf;

pub use api::{
    Control, DEFAULT_INDEX_SAMPLING, DEFAULT_WINDOW, Identification, IndexSummary, Match,
    ScanSettings, Source, build_index, identify,
};
