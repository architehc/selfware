//! Phi's observation layer.
//!
//! Status: observe-only. These modules record what the human/agent loop is
//! doing and report it. Nothing here influences agent behaviour, and nothing
//! should until recorded sessions have been evaluated.

#![allow(unused_imports)]

pub mod activity;
pub mod arena;
pub mod ledger;
pub mod observer;
pub mod policy;
pub mod project_policy;
pub mod project_tracker;
pub mod viseme;

pub use activity::*;
pub use arena::*;
pub use ledger::*;
pub use observer::*;
pub use policy::*;
pub use project_policy::*;
pub use project_tracker::*;
pub use viseme::*;

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod ledger_tests;

#[cfg(test)]
#[path = "observer_tests.rs"]
mod observer_tests;

#[cfg(test)]
#[path = "policy_tests.rs"]
mod policy_tests;
