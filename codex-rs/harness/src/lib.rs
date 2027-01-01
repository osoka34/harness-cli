//! Deterministic milestone simulator. Does not launch tools or model sessions.
//! A single writer owns an explicitly selected local database. A caller advances
//! the simulation clock and supplies typed outcomes, never raw tool output.
pub mod graph;
pub mod profile;
mod simulation;
mod store;

pub use graph::{Graph, Phase, RunState, Step, TaskSpec};
pub use profile::Profile;
pub use simulation::*;
pub use store::{Controller, Event, Receipt, Request};

#[cfg(test)]
mod formula_tests;
#[cfg(test)]
mod tests;
