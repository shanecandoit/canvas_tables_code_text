//! Core library for the local-first canvas and deterministic table pipeline.

pub mod app;
pub mod canonical;
pub mod canvas;
pub mod cas;
pub mod content;
pub mod flow;
pub mod fonts;
pub mod graph;
pub mod import;
pub mod lua;
pub mod manifest;
pub mod runtime;
pub mod starlark_rules;
pub mod store;
pub mod table_diff;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod stress_tests;
pub mod view;
pub mod watchdog;
pub mod workspace;
