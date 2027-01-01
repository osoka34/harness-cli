//! Deterministic milestone simulator. A single writer owns an explicitly
//! selected local database. The caller advances a controlled clock and
//! supplies typed observations from a mock runner.
//!
//! Use [Controller] for the original in-memory executor simulation. Use
//! [Recovery] with a dedicated disposable Git repository and artifact
//! directory to exercise restart, reconciliation and verified checkpoints.
//! Neither mode invokes a model or runs project commands. The separate
//! [isolation] API runs commands in disposable Docker fixtures.
mod archive;
mod checkpoint;
pub mod environment;
mod failure;
pub mod graph;
pub mod isolation;
pub mod ledger;
mod operations;
pub mod policy;
pub mod profile;
mod recovery;
mod simulation;
mod store;

pub use archive::{Archive, Bundle};
pub use checkpoint::{Checkpoint, Restored, Semantic, Trigger};
pub use failure::{Fault, Response};
pub use graph::{Graph, Phase, RunState, Step, TaskSpec};
pub use operations::{Effect, MockRunner, Resolution, integration_ref};
pub use profile::Profile;
pub use recovery::{Recovery, RecoveryConfig};
pub use simulation::*;
pub use store::{Controller, Event, Receipt, Request};

#[cfg(test)]
mod formula_tests;
#[cfg(test)]
mod operation_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod tests;
