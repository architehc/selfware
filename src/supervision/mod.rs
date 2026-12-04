//! Process supervision and recovery mechanisms

#![allow(unused_imports)]

pub mod circuit_breaker;
pub mod health;
pub mod run_registry;
pub mod run_supervisor;

pub use circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, CircuitState};
pub use health::{HealthStatus, Severity};
pub use run_registry::{is_terminal_status, AbortOutcome, RunRecord, RunRegistry};
pub use run_supervisor::{
    RunId, RunPauseGate, RunStatus, RunSupervisor, SteerOutcome, SubagentLogEntry,
    SubagentLogsSnapshot, SubagentOutcome, SubagentSnapshot, SubagentStartSpec, MAX_SUBAGENT_LOGS,
};
